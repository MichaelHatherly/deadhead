//! Which files hold a language's tests, read from path convention alone. A test couples to
//! the code it exercises, so placement reads a test file as a layer of its own: it never
//! proposes moving a test into the code under test. Languages are data here as in
//! [`crate::LINKAGES`]: a language's conventions are an entry in [`TEST_PATHS`], never a
//! special case in the rules that read them.

use std::path::{Component, Path, PathBuf};

use crate::ignore::IgnoreSet;

/// One path convention marking a test file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestPath {
    /// A run of directory components, `src/test` for Java, anywhere above the file.
    Dir(&'static str),
    /// The file name starts with this, `test_` for Python.
    Prefix(&'static str),
    /// The file name ends with this, `_test.go` for Go.
    Suffix(&'static str),
    /// The file name contains this, `.spec.` for TypeScript.
    Infix(&'static str),
    /// The whole file name, `conftest.py` for Python.
    Name(&'static str),
}

const JS: &[TestPath] = {
    use TestPath::{Dir, Infix};
    &[
        Infix(".test."),
        Infix(".spec."),
        Infix(".stories."),
        Dir("__tests__"),
        Dir("test"),
        Dir("tests"),
    ]
};

const C: &[TestPath] = &[TestPath::Dir("test"), TestPath::Dir("tests")];

/// Every language's test-path conventions, by name. A language missing here has no test
/// files, so placement reads every one of its files alike.
pub static TEST_PATHS: [(&str, &[TestPath]); 17] = {
    use TestPath::{Dir, Name, Prefix, Suffix};
    [
        ("go", &[Suffix("_test.go")]),
        (
            "python",
            &[
                Prefix("test_"),
                Suffix("_test.py"),
                Name("conftest.py"),
                Dir("tests"),
            ],
        ),
        ("javascript", JS),
        ("typescript", JS),
        ("rust", &[Dir("tests"), Name("tests.rs")]),
        ("java", &[Dir("src/test")]),
        (
            "ruby",
            &[
                Suffix("_spec.rb"),
                Suffix("_test.rb"),
                Dir("spec"),
                Dir("test"),
            ],
        ),
        ("julia", &[Dir("test")]),
        ("elixir", &[Suffix("_test.exs"), Dir("test")]),
        (
            "lua",
            &[
                Suffix("_spec.lua"),
                Suffix("_test.lua"),
                Dir("spec"),
                Dir("test"),
                Dir("tests"),
            ],
        ),
        ("php", &[Dir("tests")]),
        ("c", C),
        ("cpp", C),
        (
            "csharp",
            &[
                Suffix("Tests.cs"),
                Suffix("Test.cs"),
                Dir("test"),
                Dir("tests"),
            ],
        ),
        (
            "swift",
            &[Suffix("Tests.swift"), Suffix("Test.swift"), Dir("Tests")],
        ),
        ("bash", C),
        (
            "zig",
            &[
                Suffix("_test.zig"),
                Name("tests.zig"),
                Dir("test"),
                Dir("tests"),
            ],
        ),
    ]
};

/// Whether `path`, relative to its scan root, is a test file of `language`.
pub fn is_test_path(language: &str, path: &Path) -> bool {
    let Some((_, conventions)) = TEST_PATHS.iter().find(|(name, _)| *name == language) else {
        return false;
    };
    let parts: Vec<&str> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    let Some((name, dirs)) = parts.split_last() else {
        return false;
    };
    conventions.iter().any(|c| match *c {
        TestPath::Dir(run) => {
            let run: Vec<&str> = run.split('/').collect();
            dirs.windows(run.len()).any(|w| w == run.as_slice())
        }
        TestPath::Prefix(p) => name.starts_with(p),
        TestPath::Suffix(s) => name.ends_with(s),
        TestPath::Infix(s) => name.contains(s),
        TestPath::Name(n) => *name == n,
    })
}

/// Per file, in order, whether it is a test file: each `(language, path)` read below the
/// deepest of `roots` holding it, so a test directory above the scan root marks nothing. A
/// file named as a root is read by its name alone. A file matching one of `project`'s
/// patterns, or sitting in a directory that does, is a test file whatever its language.
pub fn test_files<'p>(
    files: impl IntoIterator<Item = (&'p str, &'p Path)>,
    roots: &[PathBuf],
    project: &IgnoreSet,
) -> Vec<bool> {
    files
        .into_iter()
        .map(|(language, path)| {
            let rel = roots
                .iter()
                .filter_map(|r| path.strip_prefix(r).ok())
                .min_by_key(|rel| rel.components().count())
                .unwrap_or(path);
            let rel = match rel.components().next() {
                None => path.file_name().map_or(rel, Path::new),
                Some(_) => rel,
            };
            is_test_path(language, rel) || matches_project(project, rel)
        })
        .collect()
}

/// Whether `rel`, or a directory above it, matches one of `project`'s patterns.
fn matches_project(project: &IgnoreSet, rel: &Path) -> bool {
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    (1..=parts.len()).any(|n| project.is_ignored(&parts[..n].join("/"), n < parts.len()))
}
