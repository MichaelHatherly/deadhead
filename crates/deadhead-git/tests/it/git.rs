//! The git layer reads repositories through libgit2, never the `git` binary. Every fixture
//! here is built with libgit2 too, so the suite runs where no `git` is installed.

use crate::support;

use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{Repository, RepositoryError};
use deadhead_git::GitRepository;
use git2::Signature;
use support::repo::{commit_all, gitrepo};
use tempfile::TempDir;

/// Stages `rel`, as `git add` does: its working copy, or its removal when it is gone.
fn stage(root: &Path, rel: &str) {
    let repo = git2::Repository::open(root).unwrap();
    let mut index = repo.index().unwrap();
    if root.join(rel).exists() {
        index.add_path(Path::new(rel)).unwrap();
    } else {
        index.remove_path(Path::new(rel)).unwrap();
    }
    index.write().unwrap();
}

fn open(path: &Path) -> GitRepository {
    GitRepository::discover(path).unwrap()
}

// The working directory of the repository holding a path, resolved, so relative paths
// keyed against it agree with ones keyed against a canonicalised scan root.
#[test]
fn toplevel_finds_the_root() {
    let (_dir, root, src) = gitrepo();
    assert_eq!(open(&src).toplevel(), dunce::canonicalize(&root).unwrap());
}

// A path below the root resolves to the root, not itself: a subdirectory scan must agree
// with a whole-repo one.
#[test]
fn toplevel_resolves_from_a_subdirectory() {
    let (_dir, root, src) = gitrepo();
    let nested = src.join("deep");
    fs::create_dir(&nested).unwrap();
    let file = nested.join("a.jl");
    fs::write(&file, "f() = 1\n").unwrap();
    let expected = dunce::canonicalize(&root).unwrap();
    assert_eq!(open(&nested).toplevel(), expected);
    assert_eq!(open(&file).toplevel(), expected);
}

// No repository is an error, which is how config discovery tells a repo from a bare
// directory.
#[test]
fn discover_errors_outside_a_repository() {
    let dir = TempDir::new().unwrap();
    let err = GitRepository::discover(dir.path()).unwrap_err();
    assert!(matches!(err, RepositoryError::NotARepository(_)), "{err}");
}

// The base corpus is the committed content, never the working tree.
#[test]
fn base_corpus_materialises_a_ref() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("a.jl"), "f() = 1\n").unwrap();
    commit_all(&root, "init");
    fs::write(src.join("a.jl"), "f() = 2\n").unwrap();

    let base = open(&root).base_corpus("HEAD", &[src], "base").unwrap();
    assert_eq!(base.root(), dunce::canonicalize(base.root()).unwrap());
    assert_eq!(base.paths(), [base.root().join("src")]);
    let got = fs::read_to_string(base.paths()[0].join("a.jl")).unwrap();
    assert_eq!(got, "f() = 1\n");
}

// Nested directories are created on the way down, and a file added after the ref is
// absent from the base rather than carried over from the working tree.
#[test]
fn base_corpus_reproduces_nested_paths_and_omits_later_files() {
    let (_dir, root, src) = gitrepo();
    fs::create_dir_all(src.join("deep/deeper")).unwrap();
    fs::write(src.join("deep/deeper/b.jl"), "g() = 1\n").unwrap();
    commit_all(&root, "init");
    fs::write(src.join("later.jl"), "h() = 1\n").unwrap();

    let base = open(&root).base_corpus("HEAD", &[src], "base").unwrap();
    let tsrc = &base.paths()[0];
    assert!(tsrc.join("deep/deeper/b.jl").is_file());
    assert!(!tsrc.join("later.jl").exists());
}

// Only the requested paths are written, so a scan scoped to one folder does not get the
// whole tree as its base corpus. A single file is a valid path, and the repo root takes
// everything.
#[test]
fn base_corpus_writes_only_the_requested_paths() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("a.jl"), "f() = 1\n").unwrap();
    fs::write(src.join("b.jl"), "g() = 1\n").unwrap();
    fs::create_dir(root.join("other")).unwrap();
    fs::write(root.join("other/c.jl"), "h() = 1\n").unwrap();
    commit_all(&root, "init");

    let repo = open(&root);
    let base = repo
        .base_corpus("HEAD", &[src.join("a.jl")], "base")
        .unwrap();
    assert_eq!(base.paths(), [base.root().join("src/a.jl")]);
    assert!(!base.root().join("src/b.jl").exists());
    assert!(!base.root().join("other").exists());

    let whole = repo
        .base_corpus("HEAD", std::slice::from_ref(&root), "base")
        .unwrap();
    assert_eq!(whole.paths(), [whole.root().to_owned()]);
    assert!(whole.root().join("other/c.jl").is_file());
    assert!(whole.root().join("src/b.jl").is_file());
}

// A project config above a scanned path decides how its imports resolve, so the base corpus
// carries it as the working tree does; a config off the path to the scan stays out.
#[test]
fn base_corpus_writes_the_project_configs_above_the_requested_paths() {
    let (_dir, root, src) = gitrepo();
    fs::create_dir_all(src.join("app")).unwrap();
    fs::write(src.join("app/a.ts"), "export const a = 1;\n").unwrap();
    fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
    fs::write(root.join("tsconfig.base.json"), "{}\n").unwrap();
    fs::write(src.join("jsconfig.json"), "{}\n").unwrap();
    fs::create_dir(root.join("other")).unwrap();
    fs::write(root.join("other/tsconfig.json"), "{}\n").unwrap();
    fs::write(root.join("notes.json"), "{}\n").unwrap();
    commit_all(&root, "init");

    let base = open(&root)
        .base_corpus("HEAD", &[src.join("app")], "base")
        .unwrap();
    assert_eq!(base.paths(), [base.root().join("src/app")]);
    assert!(base.root().join("tsconfig.json").is_file());
    assert!(base.root().join("tsconfig.base.json").is_file());
    assert!(base.root().join("src/jsconfig.json").is_file());
    assert!(!base.root().join("other").exists());
    assert!(!base.root().join("notes.json").exists());
}

// A `.gitattributes` above a scanned path marks files generated or vendored for a walk from
// a root above it, so the base corpus carries it as the working tree does.
#[test]
fn base_corpus_writes_the_gitattributes_above_the_requested_paths() {
    let (_dir, root, src) = gitrepo();
    fs::create_dir_all(src.join("app")).unwrap();
    fs::write(src.join("app/a.jl"), "a() = 1\n").unwrap();
    fs::write(
        root.join(".gitattributes"),
        "src/app/a.jl linguist-generated\n",
    )
    .unwrap();
    fs::write(src.join(".gitattributes"), "*.jl linguist-vendored\n").unwrap();
    fs::create_dir(root.join("other")).unwrap();
    fs::write(root.join("other/.gitattributes"), "*.jl -diff\n").unwrap();
    commit_all(&root, "init");

    let base = open(&root)
        .base_corpus("HEAD", &[src.join("app")], "base")
        .unwrap();
    assert!(base.root().join(".gitattributes").is_file());
    assert!(base.root().join("src/.gitattributes").is_file());
    assert!(!base.root().join("other").exists());
}

// A root that did not exist at the ref is the paths-are-new case, not a failure.
#[test]
fn base_corpus_drops_a_root_absent_at_the_ref() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("a.jl"), "f() = 1\n").unwrap();
    commit_all(&root, "init");
    let fresh = root.join("added");
    fs::create_dir(&fresh).unwrap();
    fs::write(fresh.join("c.jl"), "k() = 1\n").unwrap();

    let base = open(&root).base_corpus("HEAD", &[fresh], "base").unwrap();
    assert_eq!(base.paths(), [] as [std::path::PathBuf; 0]);
}

// A broken ref is misconfiguration and must not degrade into an empty base that reads as
// "everything is new". The message names the caller's own option.
#[test]
fn base_corpus_errors_on_an_unknown_ref_naming_the_keyword() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("a.jl"), "f() = 1\n").unwrap();
    commit_all(&root, "init");

    let err = open(&root)
        .base_corpus("no-such-ref", &[src], "since")
        .unwrap_err();
    assert!(matches!(err, RepositoryError::UnknownRef { .. }), "{err}");
    let msg = err.to_string();
    assert!(msg.contains("since"), "{msg}");
    assert!(msg.contains("no-such-ref"), "{msg}");
}

// The tempdir lives exactly as long as the corpus value.
#[test]
fn base_corpus_removes_its_tempdir_on_drop() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("a.jl"), "f() = 1\n").unwrap();
    commit_all(&root, "init");

    let base = open(&root).base_corpus("HEAD", &[src], "base").unwrap();
    let troot = base.root().to_owned();
    assert!(troot.exists());
    drop(base);
    assert!(!troot.exists());
}

// A symlink's blob is its target, so it comes back as a link, and an executable keeps its
// mode.
#[cfg(unix)]
#[test]
fn base_corpus_recreates_links_and_executables() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, root, src) = gitrepo();
    fs::write(src.join("a.jl"), "f() = 1\n").unwrap();
    fs::write(src.join("run.sh"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(src.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("a.jl", src.join("link.jl")).unwrap();
    commit_all(&root, "init");

    let base = open(&root).base_corpus("HEAD", &[src], "base").unwrap();
    let tsrc = &base.paths()[0];
    assert_eq!(
        fs::read_link(tsrc.join("link.jl")).unwrap(),
        Path::new("a.jl")
    );
    let mode = fs::metadata(tsrc.join("run.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111);
}

/// A repository whose working tree holds, uncommitted, each change shape
/// `changed_ranges_reads_the_new_side_lines_a_change_adds` lists.
fn repo_with_every_change_shape() -> (TempDir, PathBuf) {
    let (dir, root, src) = gitrepo();
    fs::write(src.join("many.jl"), "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n").unwrap();
    fs::write(src.join("m.jl"), "keep\ngone\nalso gone\n").unwrap();
    fs::write(src.join("a name.jl"), "h() = 1\n").unwrap();
    fs::write(src.join("dropped.jl"), "g() = 1\n").unwrap();
    fs::write(src.join("tricky.txt"), "intro\n").unwrap();
    fs::write(src.join("trailing.txt"), "one\n").unwrap();
    fs::write(src.join("bin.dat"), [0x00, 0x01, 0x02, 0x00]).unwrap();
    commit_all(&root, "init");

    // Far enough apart that the default three lines of context cannot merge them.
    fs::write(
        src.join("many.jl"),
        "a\nNEW1\nb\nc\nd\ne\nf\ng\nh\nNEW2\ni\nj\n",
    )
    .unwrap();
    // Two lines removed and one added: `fresh` lands at new-side line 2.
    fs::write(src.join("m.jl"), "keep\nfresh\n").unwrap();
    fs::write(src.join("a name.jl"), "h() = 1\nh2() = 2\n").unwrap();
    fs::remove_file(src.join("dropped.jl")).unwrap();
    fs::write(
        src.join("tricky.txt"),
        "intro\nnormal\n+++ looks like a header\n@@ looks like a hunk\n",
    )
    .unwrap();
    fs::write(src.join("trailing.txt"), "one\ntwo").unwrap();
    fs::write(src.join("bin.dat"), [0x00, 0x09, 0x02, 0x00]).unwrap();
    // A staged addition is in scope, the comparison folding the index in the way
    // `git diff <ref>` reads it. So is an untracked file, whole, even inside an untracked
    // directory: an agent's new file is the change. An ignored file is not.
    fs::write(src.join("staged.jl"), "k() = 1\nk2() = 2\n").unwrap();
    stage(&root, "src/staged.jl");
    fs::write(src.join("untracked.jl"), "u() = 1\nu2() = 2\n").unwrap();
    fs::create_dir(src.join("fresh")).unwrap();
    fs::write(src.join("fresh/new.jl"), "n() = 1\n").unwrap();
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    fs::write(src.join("noise.log"), "x\n").unwrap();

    (dir, root)
}

// Every shape a real edit produces, against hand-computed line numbers: two separated
// hunks in one file, an insertion that displaces later lines, a deletion, a path with a
// space, a binary file, a file with no trailing newline, added content that reads like
// diff syntax, a staged addition, an untracked file and an ignored one.
#[test]
fn changed_ranges_reads_the_new_side_lines_a_change_adds() {
    let (_dir, root) = repo_with_every_change_shape();
    let got = open(&root).changed_ranges("HEAD").unwrap();
    assert_eq!(got["src/many.jl"], [2..=2, 10..=10]);
    assert_eq!(got["src/m.jl"], [2..=2]);
    assert_eq!(got["src/a name.jl"], [2..=2]);
    assert_eq!(got["src/tricky.txt"], [2..=4]);
    assert_eq!(got["src/trailing.txt"], [2..=2]);
    assert_eq!(got["src/staged.jl"], [1..=2]);
    // A pure deletion adds no line, and a binary change carries no hunks at all.
    assert!(!got.contains_key("src/dropped.jl"));
    assert!(!got.contains_key("src/bin.dat"));
    assert_eq!(got["src/untracked.jl"], [1..=2]);
    assert_eq!(got["src/fresh/new.jl"], [1..=1]);
    assert!(!got.contains_key("src/noise.log"));
}

// A moved file contributes only the lines its move changed, under its new path. One
// rename is committed and one only staged, so both sides of the comparison against the
// working tree are covered.
#[test]
fn changed_ranges_reads_a_renamed_files_edits_not_the_whole_file() {
    let (_dir, root, src) = gitrepo();
    let lines: Vec<_> = (1..=20).map(|i| format!("f{i}() = {i}")).collect();
    let body = lines.join("\n") + "\n";
    fs::write(src.join("committed.jl"), &body).unwrap();
    fs::write(src.join("staged.jl"), &body).unwrap();
    let base = commit_all(&root, "init").to_string();

    fs::create_dir(src.join("moved")).unwrap();
    fs::remove_file(src.join("committed.jl")).unwrap();
    fs::write(
        src.join("moved/committed.jl"),
        body.replace("f3() = 3\n", "f3() = 30\n"),
    )
    .unwrap();
    stage(&root, "src/committed.jl");
    stage(&root, "src/moved/committed.jl");
    let repo = git2::Repository::open(&root).unwrap();
    let mut index = repo.index().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = Signature::now("t", "t@example.com").unwrap();
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    repo.commit(Some("HEAD"), &sig, &sig, "move one", &tree, &[&head])
        .unwrap();

    fs::remove_file(src.join("staged.jl")).unwrap();
    fs::write(
        src.join("moved/staged.jl"),
        body.replace("f7() = 7\n", "f7() = 70\n"),
    )
    .unwrap();
    stage(&root, "src/staged.jl");
    stage(&root, "src/moved/staged.jl");

    let got = open(&root).changed_ranges(&base).unwrap();
    let expected = [
        ("src/moved/committed.jl".to_owned(), vec![3..=3]),
        ("src/moved/staged.jl".to_owned(), vec![7..=7]),
    ];
    assert_eq!(got, expected.into_iter().collect());
}

// A move the index has not seen, `mv` with no `git add`, leaves a deleted tracked file and
// an untracked one. Untracked files are in scope whole, so the pair must be read as the
// rename it is, or every line of the moved file counts as changed.
#[test]
fn changed_ranges_pairs_an_unstaged_move() {
    let (_dir, root, src) = gitrepo();
    let lines: Vec<_> = (1..=20).map(|i| format!("f{i}() = {i}")).collect();
    let body = lines.join("\n") + "\n";
    fs::write(src.join("a.jl"), &body).unwrap();
    commit_all(&root, "init");

    fs::remove_file(src.join("a.jl")).unwrap();
    fs::create_dir(src.join("moved")).unwrap();
    fs::write(
        src.join("moved/a.jl"),
        body.replace("f5() = 5\n", "f5() = 50\n"),
    )
    .unwrap();

    let got = open(&root).changed_ranges("HEAD").unwrap();
    let expected = [("src/moved/a.jl".to_owned(), vec![5..=5])];
    assert_eq!(got, expected.into_iter().collect());
}

// A working tree matching the ref has nothing to report.
#[test]
fn changed_ranges_is_empty_for_an_unchanged_tree() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("a.jl"), "f() = 1\n").unwrap();
    commit_all(&root, "init");
    assert!(open(&root).changed_ranges("HEAD").unwrap().is_empty());
}

// The diff base is checked like the ratchet base, under its own option name.
#[test]
fn changed_ranges_errors_on_an_unknown_ref() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("a.jl"), "f() = 1\n").unwrap();
    commit_all(&root, "init");
    let msg = open(&root).changed_ranges("nope").unwrap_err().to_string();
    assert!(msg.contains("`base`") && msg.contains("nope"), "{msg}");
}
