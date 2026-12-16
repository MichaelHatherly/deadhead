use std::path::{Path, PathBuf};

use deadhead_core::{IgnoreSet, is_test_path, test_files};

fn test(language: &str, path: &str) -> bool {
    is_test_path(language, Path::new(path))
}

#[test]
fn each_language_names_its_own_test_paths() {
    assert!(test("go", "expr_type_test.go"));
    assert!(!test("go", "expr_type.go"));
    assert!(test(
        "python",
        "pandas/tests/construction/test_extract_array.py"
    ));
    assert!(test("python", "src/foo_test.py"));
    assert!(test("python", "pkg/test_io.py"));
    assert!(test("python", "conftest.py"));
    assert!(!test("python", "pandas/core/construction.py"));
    assert!(!test("python", "pandas/testing.py"));
    assert!(test("typescript", "lib/util/exec.spec.ts"));
    assert!(test("typescript", "packages/zod/src/v4/string.test.ts"));
    assert!(test("javascript", "src/__tests__/a.js"));
    assert!(test("javascript", "tests/setup/server.js"));
    assert!(!test("typescript", "lib/util/exec.ts"));
    assert!(test("typescript", "src/components/ui/tooltip.stories.tsx"));
    assert!(test("javascript", "stories/button.stories.jsx"));
    assert!(!test("typescript", "src/stories.ts"));
    assert!(test("rust", "clap_complete/tests/testsuite/bash.rs"));
    assert!(test("rust", "clap_builder/src/builder/tests.rs"));
    assert!(!test("rust", "src/builder/command.rs"));
    assert!(test("java", "src/test/java/com/x/ParserTest.java"));
    assert!(!test("java", "src/main/java/com/x/Parser.java"));
    assert!(!test("java", "test/Helper.java"));
    assert!(test("ruby", "spec/a_spec.rb"));
    assert!(test("ruby", "lib/a_spec.rb"));
    assert!(test("ruby", "test/test_puma.rb"));
    assert!(test("julia", "test/layers.jl"));
    assert!(!test("julia", "src/layers.jl"));
    assert!(test("lua", "spec/parser_spec.lua"));
    assert!(test("lua", "src/parser_spec.lua"));
    assert!(test("lua", "tests/run.lua"));
    assert!(!test("lua", "src/parser.lua"));
    assert!(test("elixir", "test/plug/conn_test.exs"));
    assert!(test("elixir", "test/support/conn_case.ex"));
    assert!(test("elixir", "apps/web/test/web_test.exs"));
    assert!(!test("elixir", "lib/plug/conn.ex"));
    assert!(test("zig", "test/behavior/align.zig"));
    assert!(test("zig", "tests/run.zig"));
    assert!(test("zig", "src/parser_test.zig"));
    assert!(test("zig", "src/tests.zig"));
    assert!(!test("zig", "src/parser.zig"));
    assert!(test("csharp", "tests/Acme.Tests/ParserTests.cs"));
    assert!(test("csharp", "test/Acme.Tests/Fixtures/Sample.cs"));
    assert!(test("csharp", "src/Acme.Tests/ParserTest.cs"));
    assert!(!test("csharp", "src/Acme/Parser.cs"));
    assert!(!test("csharp", "src/Acme/Contest.cs"));
    assert!(test("swift", "Tests/AcmeTests/ParserTests.swift"));
    assert!(test("swift", "Tests/AcmeTests/Fixtures/Sample.swift"));
    assert!(test("swift", "AcmeTests/ParserTest.swift"));
    assert!(!test("swift", "Sources/Acme/Parser.swift"));
    assert!(!test("swift", "Sources/Acme/Contest.swift"));
    assert!(test("php", "tests/Monolog/LoggerTest.php"));
    assert!(test("c", "test/test-fs.c"));
    assert!(test("cpp", "tests/SelfTest/a.cpp"));
    assert!(!test("cpp", "src/catch2/a.cpp"));
}

#[test]
fn a_directory_matches_only_as_a_whole_directory_component() {
    assert!(!test("julia", "contest/a.jl"));
    assert!(!test("julia", "src/test.jl"));
    assert!(!test("java", "src/testing/A.java"));
}

#[test]
fn a_language_without_an_entry_has_no_test_paths() {
    assert!(!test("starlark", "tests/a.bzl"));
}

// A test directory above the scan root says nothing about the files under it.
#[test]
fn test_files_reads_each_path_below_its_scan_root() {
    let roots = [PathBuf::from("/home/test/repo")];
    let files = [
        ("julia", PathBuf::from("/home/test/repo/src/a.jl")),
        ("julia", PathBuf::from("/home/test/repo/test/a.jl")),
    ];
    let got = test_files(
        files.iter().map(|(l, p)| (*l, p.as_path())),
        &roots,
        &IgnoreSet::default(),
    );
    assert_eq!(got, vec![false, true]);
}

// A file named as a root is read by its own name.
#[test]
fn test_files_reads_a_file_root_by_its_name() {
    let roots = [PathBuf::from("/r/test/expr_test.go")];
    let files = [("go", roots[0].as_path())];
    assert_eq!(test_files(files, &roots, &IgnoreSet::default()), vec![true]);
}

// A project's own patterns mark more test files, a name or a directory, matched below the
// scan root as `ignore` patterns are; a language's conventions still apply.
#[test]
fn test_files_reads_a_projects_own_test_patterns() {
    let roots = [PathBuf::from("/r")];
    let extra = IgnoreSet::new(["*-spec-support.*", "support/"]).unwrap();
    let files = [
        ("typescript", PathBuf::from("/r/src/tool-spec-support.ts")),
        ("typescript", PathBuf::from("/r/src/support/log.ts")),
        ("typescript", PathBuf::from("/r/src/a.spec.ts")),
        ("typescript", PathBuf::from("/r/src/tool.ts")),
    ];
    let got = test_files(files.iter().map(|(l, p)| (*l, p.as_path())), &roots, &extra);
    assert_eq!(got, vec![true, true, true, false]);
}
