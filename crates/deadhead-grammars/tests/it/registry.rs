use std::path::Path;

use deadhead_core::{GrammarSource, TEST_PATHS};
use deadhead_grammars::Registry;

const LANGUAGES: [&str; 17] = [
    "bash",
    "c",
    "cpp",
    "csharp",
    "elixir",
    "go",
    "java",
    "javascript",
    "julia",
    "lua",
    "php",
    "python",
    "ruby",
    "rust",
    "swift",
    "typescript",
    "zig",
];

// TypeScript ships two grammars, its TSX dialect one more profile under the same name, and
// JavaScript's JSX dialect is one more for `.jsx`.
#[test]
fn registry_ships_the_seventeen_languages() {
    let registry = Registry::new();
    let mut names: Vec<_> = registry.profiles().map(|p| &*p.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names, LANGUAGES);
    for name in LANGUAGES {
        let base = registry.language(name).unwrap();
        assert_eq!((&*base.name, base.dialect.as_deref()), (name, None));
    }
    let dialects: Vec<_> = registry
        .profiles()
        .filter_map(|p| p.dialect.as_deref())
        .collect();
    assert_eq!(dialects, ["jsx", "tsx"]);
    assert_eq!(
        registry.dialect("jsx").map(|p| &*p.name),
        Some("javascript")
    );
    assert!(registry.dialect("typescript").is_none());
    assert!(registry.language("cobol").is_none());
}

#[test]
fn scopes_and_imports_queries_match_the_bundled_files() {
    let registry = Registry::new();
    for name in LANGUAGES {
        let profile = registry.language(name).unwrap();
        assert!(profile.scopes.is_some(), "{name} has a scopes query");
        let has_imports = name != "bash";
        assert_eq!(profile.imports.is_some(), has_imports, "{name} imports");
    }
}

// A shipped language with no entry would have every test proposed into the code it tests.
#[test]
fn every_shipped_language_names_its_test_paths() {
    let mut names: Vec<_> = TEST_PATHS.iter().map(|(n, _)| *n).collect();
    names.sort_unstable();
    assert_eq!(names, LANGUAGES);
}

fn language_for(path: &str) -> Option<String> {
    Registry::new()
        .for_path(Path::new(path))
        .map(|p| p.name.to_string())
}

// Every extension a profile claims maps to its language, and a file with none of them maps to
// nothing.
#[test]
fn each_shipped_extension_maps_to_its_language() {
    let expected = [
        ("jl", "julia"),
        ("lua", "lua"),
        ("ex", "elixir"),
        ("exs", "elixir"),
        ("zig", "zig"),
        ("cs", "csharp"),
        ("swift", "swift"),
        ("py", "python"),
        ("sh", "bash"),
        ("bash", "bash"),
        ("zsh", "bash"),
        ("c", "c"),
        ("h", "c"),
        ("cpp", "cpp"),
        ("cc", "cpp"),
        ("cxx", "cpp"),
        ("hpp", "cpp"),
        ("hh", "cpp"),
        ("hxx", "cpp"),
        ("go", "go"),
        ("java", "java"),
        ("js", "javascript"),
        ("mjs", "javascript"),
        ("cjs", "javascript"),
        ("jsx", "javascript"),
        ("php", "php"),
        ("rb", "ruby"),
        ("rs", "rust"),
        ("ts", "typescript"),
        ("tsx", "typescript"),
    ];
    for (ext, lang) in expected {
        assert_eq!(
            language_for(&format!("src/file.{ext}")).as_deref(),
            Some(lang),
            "{ext}"
        );
    }
    let claimed: usize = Registry::new().profiles().map(|p| p.extensions.len()).sum();
    assert_eq!(claimed, expected.len());
    assert_eq!(language_for("README.md").as_deref(), None);
}

#[test]
fn extension_lookup_ignores_case_and_needs_a_real_extension() {
    assert_eq!(language_for("Main.CPP").as_deref(), Some("cpp"));
    assert_eq!(language_for("dir.rs/Makefile").as_deref(), None);
    assert_eq!(language_for(".bash").as_deref(), None);
}

#[test]
fn no_shipped_extension_is_unparseable() {
    let registry = Registry::new();
    assert_eq!(language_for("view.tsx").as_deref(), Some("typescript"));
    assert_eq!(language_for("view.jsx").as_deref(), Some("javascript"));
    for path in ["view.tsx", "view.ts", "README.md"] {
        assert_eq!(registry.unparseable_reason(Path::new(path)), None, "{path}");
    }
}
