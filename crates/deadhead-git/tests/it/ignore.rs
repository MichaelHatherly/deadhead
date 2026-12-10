//! The walk leaves out what git ignores, read through a repository's ignore rules and index.

use crate::support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{
    AnalyzeRequest, ConfigChoice, ConfigSources, IgnoreSet, LeftOut, Repository, SourceLimits,
    analyze, collect_corpus, left_out,
};
use deadhead_git::GitRepository;
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use support::repo::{commit_all, gitrepo};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// The files a walk of `root` collects, consulting the repository holding it.
fn walk(root: &Path) -> Vec<String> {
    let repo = GitRepository::discover(root).unwrap();
    let git = repo.ignored_paths().unwrap();
    let corpus = collect_corpus(
        &[root],
        &IgnoreSet::default(),
        &SourceLimits::default(),
        &Registry::new(),
        None,
        None,
        Some(git.as_ref()),
    )
    .unwrap();
    names(root, &corpus.files)
}

fn names(root: &Path, files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|f| {
            f.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

#[test]
fn a_walk_leaves_out_what_gitignore_files_ignore() {
    let (_dir, root, _) = gitrepo();
    write(
        &root.join(".gitignore"),
        "# build output\nbuild/\n*.gen.jl\n/top.jl\n",
    );
    write(&root.join("s.jl"), "x = 1\n");
    write(&root.join("top.jl"), "x = 1\n");
    write(&root.join("build/b.jl"), "x = 1\n");
    write(&root.join("x.gen.jl"), "x = 1\n");
    write(&root.join("sub/.gitignore"), "local.jl\n");
    write(&root.join("sub/local.jl"), "x = 1\n");
    write(&root.join("sub/top.jl"), "x = 1\n");
    write(&root.join("local.jl"), "x = 1\n");
    assert_eq!(walk(&root), ["local.jl", "s.jl", "sub/top.jl"]);
}

// Git never ignores a file its index tracks, whatever a `.gitignore` added later says.
#[test]
fn a_tracked_file_an_ignore_pattern_matches_is_read() {
    let (_dir, root, _) = gitrepo();
    write(&root.join("docs/code/hammer.jl"), "x = 1\n");
    commit_all(&root, "track");
    write(&root.join(".gitignore"), "*.jl\ndocs/\n");
    write(&root.join("docs/code/new.jl"), "x = 1\n");
    write(&root.join("new.jl"), "x = 1\n");
    assert_eq!(walk(&root), ["docs/code/hammer.jl"]);
}

#[test]
fn a_walk_below_the_top_reads_the_ignore_rules_above_it() {
    let (_dir, top, _) = gitrepo();
    write(&top.join(".git/info/exclude"), "scratch.jl\n");
    write(&top.join(".gitignore"), "out/\n/src/pkg/anchored.jl\n");
    write(&top.join("src/.gitignore"), "*.tmp.jl\n");
    write(&top.join("src/pkg/a.jl"), "x = 1\n");
    write(&top.join("src/pkg/anchored.jl"), "x = 1\n");
    write(&top.join("src/pkg/out/o.jl"), "x = 1\n");
    write(&top.join("src/pkg/scratch.jl"), "x = 1\n");
    write(&top.join("src/pkg/x.tmp.jl"), "x = 1\n");
    assert_eq!(walk(&top.join("src/pkg")), ["a.jl"]);
}

#[test]
fn left_out_says_git_ignores_a_path() {
    let (_dir, root, _) = gitrepo();
    write(&root.join(".gitignore"), "build/\n");
    write(&root.join("build/b.jl"), "x = 1\n");
    let repo = GitRepository::discover(&root).unwrap();
    let git = repo.ignored_paths().unwrap();
    let why = left_out(
        &root,
        &root.join("build/b.jl"),
        &IgnoreSet::default(),
        Some(git.as_ref()),
    );
    assert_eq!(
        why,
        Some(LeftOut::GitIgnored {
            path: root.join("build")
        })
    );
}

/// A function nesting six `if` blocks, so each file holding one reports a finding.
const DEEP: &str = "function f(x)\nif x > 1\nif x > 2\nif x > 3\nif x > 4\nif x > 5\nif x > 6\nreturn x\nend\nend\nend\nend\nend\nend\nend\n";

/// The files a scan of `root` reported a finding in.
fn reported(root: &Path) -> Vec<String> {
    let repo = GitRepository::discover(root).unwrap();
    let request = AnalyzeRequest {
        config: ConfigChoice::Discover(ConfigSources {
            toplevel: Some(root.to_owned()),
            ..ConfigSources::default()
        }),
        repository: Some(&repo),
        scripts: Some(LuaHost::builtin()),
        ..AnalyzeRequest::new(vec![root.to_owned()])
    };
    let findings = analyze(&request, &Registry::new()).unwrap().findings;
    let files: BTreeSet<PathBuf> = findings
        .iter()
        .map(|f| PathBuf::from(&f.locations[0].file))
        .collect();
    names(root, &files.into_iter().collect::<Vec<_>>())
}

#[test]
fn a_scan_reads_git_ignored_paths_only_when_scan_gitignored_is_set() {
    let (_dir, root, _) = gitrepo();
    write(&root.join(".gitignore"), "build/\n");
    write(&root.join("a.jl"), DEEP);
    write(&root.join("build/b.jl"), DEEP);
    assert_eq!(reported(&root), ["a.jl"]);
    write(&root.join(".deadhead.toml"), "scan_gitignored = true\n");
    assert_eq!(reported(&root), ["a.jl", "build/b.jl"]);
}
