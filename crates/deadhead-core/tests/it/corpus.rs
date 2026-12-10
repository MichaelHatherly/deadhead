use crate::support;

use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{CorpusError, IgnoreSet, SkipReason, SourceLimits, collect_corpus};
use support::grammars::TestGrammars;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn names(root: &Path, files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|f| f.strip_prefix(root).unwrap().to_string_lossy().into_owned())
        .collect()
}

fn collect(root: &Path, ignore: &[&str]) -> Vec<String> {
    let set = IgnoreSet::new(ignore).unwrap();
    let corpus = collect_corpus(
        &[root],
        &set,
        &SourceLimits::default(),
        &TestGrammars::new(),
        None,
        None,
        None,
    )
    .unwrap();
    names(root, &corpus.files)
}

#[test]
fn an_ignored_directory_leaves_the_corpus() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("vendor/v.jl"), "f(x) = x\n");
    write(&dir.path().join("s.jl"), "g(x) = x\n");
    assert_eq!(collect(dir.path(), &[]), ["s.jl", "vendor/v.jl"]);
    assert_eq!(collect(dir.path(), &["vendor/"]), ["s.jl"]);
}

#[test]
fn collection_honours_negation() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("drop.jl"), "f() = 1\n");
    write(&dir.path().join("keep.jl"), "g() = 1\n");
    assert_eq!(collect(dir.path(), &["*.jl", "!keep.jl"]), ["keep.jl"]);
}

#[test]
fn ignore_is_a_no_op_for_a_single_named_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("v.jl");
    write(&file, "f() = 1\n");
    let set = IgnoreSet::new(["*.jl"]).unwrap();
    let corpus = collect_corpus(
        &[&file],
        &set,
        &SourceLimits::default(),
        &TestGrammars::new(),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(corpus.files, [file]);
}

#[test]
fn collection_prunes_dot_directories_and_unknown_files() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join(".git/hook.py"), "x = 1\n");
    write(&dir.path().join("README.md"), "# r\n");
    write(&dir.path().join("b/m.py"), "x = 1\n");
    write(&dir.path().join("a.jl"), "x = 1\n");
    assert_eq!(collect(dir.path(), &[]), ["a.jl", "b/m.py"]);
}

#[test]
fn an_unparseable_file_is_skipped_not_collected() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("a.tsx"), "x\n");
    write(&dir.path().join("b.tsx"), "x\n");
    write(&dir.path().join("a.jl"), "x = 1\n");
    let set = IgnoreSet::new(["b.tsx"]).unwrap();
    let corpus = collect_corpus(
        &[dir.path()],
        &set,
        &SourceLimits::default(),
        &TestGrammars::new(),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(names(dir.path(), &corpus.files), ["a.jl"]);
    assert_eq!(names(dir.path(), &corpus.skipped), ["a.tsx"]);

    let named = dir.path().join("a.tsx");
    let corpus = collect_corpus(
        &[&named],
        &set,
        &SourceLimits::default(),
        &TestGrammars::new(),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(corpus.files, [] as [std::path::PathBuf; 0]);
    assert_eq!(corpus.skipped, [named]);
}

#[test]
fn a_root_named_twice_is_collected_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jl");
    write(&file, "x = 1\n");
    let set = IgnoreSet::default();
    let corpus = collect_corpus(
        &[dir.path(), file.as_path()],
        &set,
        &SourceLimits::default(),
        &TestGrammars::new(),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(corpus.files, [file]);
}

#[test]
fn overlapping_roots_collect_a_file_once_under_its_first_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("src/a.jl");
    write(&file, "x = 1\n");
    let set = IgnoreSet::default();
    let corpus = collect_corpus(
        &[dir.path().to_owned(), dir.path().join("src/../src")],
        &set,
        &SourceLimits::default(),
        &TestGrammars::new(),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(corpus.files, [file]);
}

#[test]
fn a_named_file_needs_a_language() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    write(&file, "x\n");
    let set = IgnoreSet::default();
    let grammars = TestGrammars::new();
    assert!(matches!(
        collect_corpus(
            &[&file],
            &set,
            &SourceLimits::default(),
            &grammars,
            None,
            None,
            None
        ),
        Err(CorpusError::UnknownLanguage { .. })
    ));
    let forced = collect_corpus(
        &[&file],
        &set,
        &SourceLimits::default(),
        &grammars,
        Some("julia"),
        None,
        None,
    )
    .unwrap();
    assert_eq!(forced.files, [file]);
    assert!(matches!(
        collect_corpus(
            &[dir.path().join("missing.jl")],
            &set,
            &SourceLimits::default(),
            &grammars,
            None,
            None,
            None
        ),
        Err(CorpusError::NoSuchPath { .. })
    ));
    let none: [&Path; 0] = [];
    assert!(matches!(
        collect_corpus(
            &none,
            &set,
            &SourceLimits::default(),
            &grammars,
            None,
            None,
            None
        ),
        Err(CorpusError::NoPaths)
    ));
}

#[cfg(unix)]
#[test]
fn a_dangling_symlink_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("a.jl"), "f() = 1\n");
    std::os::unix::fs::symlink("nowhere.jl", dir.path().join("b.jl")).unwrap();
    assert_eq!(collect(dir.path(), &[]), ["a.jl"]);
}

#[cfg(unix)]
#[test]
fn a_file_reached_through_a_symlink_is_collected_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    write(&root.join("m.jl"), "f() = 1\n");
    write(&dir.path().join("outside.jl"), "g() = 1\n");
    std::os::unix::fs::symlink("m.jl", root.join("a.jl")).unwrap();
    std::os::unix::fs::symlink("m.jl", root.join("z.jl")).unwrap();
    std::os::unix::fs::symlink("../outside.jl", root.join("l1.jl")).unwrap();
    std::os::unix::fs::symlink("../outside.jl", root.join("l2.jl")).unwrap();
    assert_eq!(collect(&root, &[]), ["l1.jl", "m.jl"]);
}

// A submodule's checkout holds a `.git` file and a nested clone a `.git` directory. Git
// treats either as another repository's boundary, and the base corpus never writes one.
#[test]
fn a_directory_holding_another_repository_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join(".git/HEAD"), "ref: refs/heads/main\n");
    write(&dir.path().join("a.jl"), "x = 1\n");
    write(
        &dir.path().join("vendor/sub/.git"),
        "gitdir: ../../.git/modules/sub\n",
    );
    write(&dir.path().join("vendor/sub/v.jl"), "x = 1\n");
    write(
        &dir.path().join("vendor/clone/.git/HEAD"),
        "ref: refs/heads/main\n",
    );
    write(&dir.path().join("vendor/clone/c.jl"), "x = 1\n");
    write(&dir.path().join("vendor/own.jl"), "x = 1\n");
    assert_eq!(collect(dir.path(), &[]), ["a.jl", "vendor/own.jl"]);
    // A root is read even when it is a repository of its own.
    let sub = dir.path().join("vendor/sub");
    assert_eq!(collect(&sub, &[]), ["v.jl"]);
}

fn collect_limited(root: &Path, limits: &SourceLimits) -> (Vec<String>, Vec<(String, SkipReason)>) {
    let set = IgnoreSet::default();
    let corpus = collect_corpus(
        &[root],
        &set,
        limits,
        &TestGrammars::new(),
        None,
        None,
        None,
    )
    .unwrap();
    let skipped = corpus
        .skipped_files
        .into_iter()
        .map(|s| {
            let name = s
                .path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            (name, s.reason)
        })
        .collect();
    (names(root, &corpus.files), skipped)
}

fn generated_attribute(file: PathBuf) -> SkipReason {
    SkipReason::LinguistGenerated { attributes: file }
}

#[test]
fn a_file_gitattributes_marks_linguist_generated_is_skipped_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        &root.join(".gitattributes"),
        "# generated\nsrc/parser.c.jl linguist-generated\ngen/** linguist-generated=true\n\
         *.py linguist-generated\nkeep.py -linguist-generated\n",
    );
    write(&root.join("src/parser.c.jl"), "x = 1\n");
    write(&root.join("src/own.jl"), "x = 1\n");
    write(&root.join("gen/deep/g.jl"), "x = 1\n");
    write(&root.join("a/b.py"), "x = 1\n");
    write(&root.join("keep.py"), "x = 1\n");
    // A nested file's patterns are relative to its directory and override the root's.
    write(
        &root.join("a/.gitattributes"),
        "b.py linguist-generated=false\nc.jl linguist-generated\n",
    );
    write(&root.join("a/c.jl"), "x = 1\n");
    write(&root.join("c.jl"), "x = 1\n");
    let (files, skipped) = collect_limited(root, &SourceLimits::default());
    assert_eq!(files, ["c.jl", "keep.py", "a/b.py", "src/own.jl"]);
    assert_eq!(
        skipped,
        [
            (
                "a/c.jl".to_owned(),
                generated_attribute(root.join("a/.gitattributes"))
            ),
            (
                "gen/deep/g.jl".to_owned(),
                generated_attribute(root.join(".gitattributes"))
            ),
            (
                "src/parser.c.jl".to_owned(),
                generated_attribute(root.join(".gitattributes"))
            ),
        ]
    );
}

// A file a `.gitattributes` marks `linguist-vendored` is another project's code, left out as
// a generated file is. The two attributes resolve independently, each read again by its own
// switch, and generated is the reason given for a file both mark.
#[test]
fn a_file_gitattributes_marks_linguist_vendored_is_skipped_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        &root.join(".gitattributes"),
        "vendor/** linguist-vendored\nvendor/own.jl -linguist-vendored\n\
         vendor/gen.jl linguist-generated\n",
    );
    write(&root.join("vendor/lib/a.jl"), "x = 1\n");
    write(&root.join("vendor/own.jl"), "x = 1\n");
    write(&root.join("vendor/gen.jl"), "x = 1\n");
    write(&root.join("src.jl"), "x = 1\n");
    let attributes = root.join(".gitattributes");
    let vendored = SkipReason::LinguistVendored {
        attributes: attributes.clone(),
    };
    let (files, skipped) = collect_limited(root, &SourceLimits::default());
    assert_eq!(files, ["src.jl", "vendor/own.jl"]);
    assert_eq!(
        skipped,
        [
            ("vendor/gen.jl".to_owned(), generated_attribute(attributes)),
            ("vendor/lib/a.jl".to_owned(), vendored.clone()),
        ]
    );
    let limits = SourceLimits {
        scan_generated: true,
        ..SourceLimits::default()
    };
    let (files, skipped) = collect_limited(root, &limits);
    assert_eq!(files, ["src.jl", "vendor/own.jl"]);
    assert_eq!(
        skipped,
        [
            ("vendor/gen.jl".to_owned(), vendored.clone()),
            ("vendor/lib/a.jl".to_owned(), vendored),
        ]
    );
    let limits = SourceLimits {
        scan_vendored: true,
        ..SourceLimits::default()
    };
    let (files, _) = collect_limited(root, &limits);
    assert_eq!(files, ["src.jl", "vendor/own.jl", "vendor/lib/a.jl"]);
}

#[test]
fn a_generated_marker_near_the_top_skips_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        &root.join("a.jl"),
        "# This file is automatically @generated by x.\nf() = 1\n",
    );
    write(
        &root.join("b.py"),
        "\n# Code generated by protoc. DO NOT EDIT.\nx = 1\n",
    );
    write(
        &root.join("c.py"),
        "# Generated by the protocol buffer compiler.  DO NOT EDIT!\n",
    );
    write(
        &root.join("d.jl"),
        "#= <auto-generated>\n   by a tool =#\nf() = 1\n",
    );
    // The fifth line is the last one read once code has started.
    write(&root.join("e.jl"), "\n\n\n\n# @generated\nf() = 1\n");
    write(
        &root.join("late.jl"),
        "x = 1\n\n\n\n\n# @generated\nf() = 1\n",
    );
    // A marker outside a comment is code: Julia's macro, a generator's string.
    write(
        &root.join("macro.jl"),
        "@generated function f(x)\n    :(x)\nend\n",
    );
    write(
        &root.join("gen.py"),
        "HEADER = '# Code generated by gen.py. DO NOT EDIT.'\n",
    );
    write(
        &root.join("plain.py"),
        "# generated by hand, edit freely\nx = 1\n",
    );
    let (files, skipped) = collect_limited(root, &SourceLimits::default());
    assert_eq!(files, ["gen.py", "late.jl", "macro.jl", "plain.py"]);
    let marker = |line| SkipReason::GeneratedMarker { line };
    assert_eq!(
        skipped,
        [
            ("a.jl".to_owned(), marker(1)),
            ("b.py".to_owned(), marker(2)),
            ("c.py".to_owned(), marker(1)),
            ("d.jl".to_owned(), marker(1)),
            ("e.jl".to_owned(), marker(5)),
        ]
    );
}

#[test]
fn a_file_over_the_byte_limit_is_skipped_whatever_marks_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(&root.join("big.jl"), &"x = 1\n".repeat(100));
    write(&root.join("small.jl"), "x = 1\n");
    write(&root.join("gen.jl"), "# @generated\nx = 1\n");
    let limits = SourceLimits {
        scan_generated: true,
        max_file_bytes: 100,
        ..SourceLimits::default()
    };
    let (files, skipped) = collect_limited(root, &limits);
    assert_eq!(files, ["gen.jl", "small.jl"]);
    let too_large = SkipReason::TooLarge {
        bytes: 600,
        limit: 100,
    };
    assert_eq!(skipped, [("big.jl".to_owned(), too_large)]);
}

#[test]
fn scan_generated_reads_marked_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".gitattributes"), "a.jl linguist-generated\n");
    write(&root.join("a.jl"), "x = 1\n");
    write(&root.join("b.jl"), "# @generated\nx = 1\n");
    let limits = SourceLimits {
        scan_generated: true,
        ..SourceLimits::default()
    };
    let (files, skipped) = collect_limited(root, &limits);
    assert_eq!(files, ["a.jl", "b.jl"]);
    assert_eq!(
        skipped,
        [] as [(std::string::String, deadhead_core::SkipReason); 0]
    );
}

#[test]
fn a_named_file_is_read_however_it_is_marked() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jl");
    write(&file, "# @generated\nx = 1\n");
    let limits = SourceLimits {
        max_file_bytes: 1,
        ..SourceLimits::default()
    };
    let set = IgnoreSet::default();
    let corpus = collect_corpus(
        &[&file],
        &set,
        &limits,
        &TestGrammars::new(),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(corpus.files, [file]);
    assert_eq!(corpus.skipped_files, [] as [deadhead_core::SkippedFile; 0]);
}

// A walk keeps each file's marker verdict in the digest cache under the file's metadata, so a
// later walk of an unchanged file reads none of its bytes, and an edited file is read again.
#[test]
fn the_digest_cache_keeps_a_files_marker_verdict() {
    use deadhead_core::DigestCache;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("src");
    write(&root.join("gen.jl"), "# @generated\nx = 1\n");
    write(&root.join("plain.jl"), "x = 1\n");
    let cache_dir = dir.path().join("cache");
    let walk = |cache: &DigestCache| {
        let set = IgnoreSet::default();
        let limits = SourceLimits::default();
        let corpus = collect_corpus(
            &[&root],
            &set,
            &limits,
            &TestGrammars::new(),
            None,
            Some(cache),
            None,
        )
        .unwrap();
        let skipped: Vec<String> = names(
            &root,
            &corpus
                .skipped_files
                .iter()
                .map(|s| s.path.clone())
                .collect::<Vec<_>>(),
        );
        (names(&root, &corpus.files), skipped)
    };
    let cold = DigestCache::new(cache_dir.clone());
    assert_eq!(
        walk(&cold),
        (vec!["plain.jl".to_owned()], vec!["gen.jl".to_owned()])
    );
    assert_eq!(
        (cold.stats().screen_hits, cold.stats().screen_stores),
        (0, 2)
    );
    assert!(cold.stats().wrote());
    cold.publish().unwrap();
    assert_eq!(cold.info().unwrap().screens, 2);

    let warm = DigestCache::new(cache_dir.clone());
    assert_eq!(
        walk(&warm),
        (vec!["plain.jl".to_owned()], vec!["gen.jl".to_owned()])
    );
    assert_eq!(
        (warm.stats().screen_hits, warm.stats().screen_stores),
        (2, 0)
    );
    drop(warm);

    write(&root.join("plain.jl"), "# @generated by a tool\nx = 1\n");
    let edited = DigestCache::new(cache_dir);
    assert_eq!(
        walk(&edited),
        (vec![], vec!["gen.jl".to_owned(), "plain.jl".to_owned()])
    );
    assert_eq!(
        (edited.stats().screen_hits, edited.stats().screen_stores),
        (1, 1)
    );
}

// A generator's note often sits below a license block, past the fifth line, so the whole
// leading run of comments is read, and a note may span the lines of one comment block.
#[test]
fn a_generated_note_below_a_license_block_skips_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let license =
        "#\n# Copyright (C) 2025 A. Author\n#\n# Licensed under the Apache License\n#\n\n";
    write(
        &root.join("lexbor.py"),
        &format!(
            "{license}# Caution!\n# This file generated by the script \"build.pl\"!\n\
             # Do not change this file!\n\nx = 1\n"
        ),
    );
    write(
        &root.join("go.py"),
        &format!("{license}# Code generated by stringer. DO NOT EDIT.\n\nx = 1\n"),
    );
    // The note and the warning sit in different blocks, so neither block marks the file.
    write(
        &root.join("split.py"),
        &format!("{license}# generated by hand\n\n# do not edit casually\nx = 1\n"),
    );
    // Past the leading comments the file is code, whatever its comments say.
    write(
        &root.join("code.py"),
        &format!("{license}x = 1\n# Code generated by stringer. DO NOT EDIT.\n"),
    );
    let (files, skipped) = collect_limited(root, &SourceLimits::default());
    assert_eq!(files, ["code.py", "split.py"]);
    let marker = |line| SkipReason::GeneratedMarker { line };
    assert_eq!(
        skipped,
        [
            ("go.py".to_owned(), marker(7)),
            ("lexbor.py".to_owned(), marker(8))
        ]
    );
}
