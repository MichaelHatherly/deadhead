//! Statically linked tree-sitter grammars, their bundled queries, and the language registry.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use deadhead_core::{GrammarSource, LanguageProfile, path_extension};

/// The languages deadhead ships, with the extension table that resolves a path to one.
#[derive(Debug)]
pub struct Registry {
    profiles: Vec<LanguageProfile>,
    by_extension: HashMap<Cow<'static, str>, usize>,
}

impl Registry {
    pub fn new() -> Self {
        let profiles = builtin_profiles();
        let by_extension = profiles
            .iter()
            .enumerate()
            .flat_map(|(i, p)| p.extensions.iter().map(move |ext| (ext.clone(), i)))
            .collect();
        Self {
            profiles,
            by_extension,
        }
    }

    /// Every profile, in a fixed order.
    pub fn profiles(&self) -> impl Iterator<Item = &LanguageProfile> {
        self.profiles.iter()
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl GrammarSource for Registry {
    /// The language's base profile. A dialect shares its name and is reached by extension.
    // deadhead-ignore: duplicate -- one-line lookup by name; the overlay and the registry hold different lists
    fn language(&self, name: &str) -> Option<&LanguageProfile> {
        self.profiles.iter().find(|p| p.name == name)
    }

    fn for_path(&self, path: &Path) -> Option<&LanguageProfile> {
        let ext = path_extension(path)?;
        self.by_extension
            .get(ext.as_str())
            .map(|&i| &self.profiles[i])
    }
}

// PHP is the HTML-embedding grammar, the variant the `tree_sitter_php_jll` package Dendro.jl
// loads by default.
fn builtin_profiles() -> Vec<LanguageProfile> {
    let mut profiles = vec![
        LanguageProfile::new(
            "bash",
            &["sh", "bash", "zsh"],
            tree_sitter_bash::LANGUAGE.into(),
            include_str!("../queries/bash.scm"),
        )
        .with_line_comment("#")
        .with_scopes(include_str!("../queries/bash.scopes.scm")),
    ];
    profiles.extend(c_profiles());
    profiles.extend([
        LanguageProfile::new(
            "go",
            &["go"],
            tree_sitter_go::LANGUAGE.into(),
            include_str!("../queries/go.scm"),
        )
        .with_line_comment("//")
        .with_block_comment("/*", "*/")
        .with_scopes(include_str!("../queries/go.scopes.scm"))
        .with_imports(include_str!("../queries/go.imports.scm")),
        LanguageProfile::new(
            "java",
            &["java"],
            tree_sitter_java::LANGUAGE.into(),
            include_str!("../queries/java.scm"),
        )
        .with_line_comment("//")
        .with_block_comment("/*", "*/")
        .with_scopes(include_str!("../queries/java.scopes.scm"))
        .with_imports(include_str!("../queries/java.imports.scm")),
        LanguageProfile::new(
            "javascript",
            &["js", "mjs", "cjs", "jsx"],
            tree_sitter_javascript::LANGUAGE.into(),
            concat!(
                include_str!("../queries/javascript.scm"),
                include_str!("../queries/jsx.scm")
            ),
        )
        .with_line_comment("//")
        .with_block_comment("/*", "*/")
        .with_scopes(include_str!("../queries/javascript.scopes.scm"))
        .with_imports(include_str!("../queries/javascript.imports.scm")),
        LanguageProfile::new(
            "julia",
            &["jl"],
            tree_sitter_julia::LANGUAGE.into(),
            include_str!("../queries/julia.scm"),
        )
        .with_line_comment("#")
        .with_block_comment("#=", "=#")
        .with_scopes(include_str!("../queries/julia.scopes.scm"))
        .with_imports(include_str!("../queries/julia.imports.scm")),
        LanguageProfile::new(
            "php",
            &["php"],
            tree_sitter_php::LANGUAGE_PHP.into(),
            include_str!("../queries/php.scm"),
        )
        .with_line_comment("//")
        .with_line_comment("#")
        .with_block_comment("/*", "*/")
        .with_file_opener("<?php")
        .with_scopes(include_str!("../queries/php.scopes.scm"))
        .with_imports(include_str!("../queries/php.imports.scm")),
        LanguageProfile::new(
            "python",
            &["py"],
            tree_sitter_python::LANGUAGE.into(),
            include_str!("../queries/python.scm"),
        )
        .with_line_comment("#")
        .with_scopes(include_str!("../queries/python.scopes.scm"))
        .with_imports(include_str!("../queries/python.imports.scm")),
        LanguageProfile::new(
            "ruby",
            &["rb"],
            tree_sitter_ruby::LANGUAGE.into(),
            include_str!("../queries/ruby.scm"),
        )
        .with_line_comment("#")
        .with_scopes(include_str!("../queries/ruby.scopes.scm"))
        .with_imports(include_str!("../queries/ruby.imports.scm")),
        LanguageProfile::new(
            "rust",
            &["rs"],
            tree_sitter_rust::LANGUAGE.into(),
            include_str!("../queries/rust.scm"),
        )
        .with_line_comment("//")
        .with_block_comment("/*", "*/")
        .with_scopes(include_str!("../queries/rust.scopes.scm"))
        .with_imports(include_str!("../queries/rust.imports.scm")),
    ]);
    profiles.extend(typescript_profiles());
    profiles
}

// C and C++ are separate grammars with the same comment syntax and include model.
fn c_profiles() -> [LanguageProfile; 2] {
    [
        LanguageProfile::new(
            "c",
            &["c", "h"],
            tree_sitter_c::LANGUAGE.into(),
            include_str!("../queries/c.scm"),
        )
        .with_line_comment("//")
        .with_block_comment("/*", "*/")
        .with_scopes(include_str!("../queries/c.scopes.scm"))
        .with_imports(include_str!("../queries/c.imports.scm")),
        LanguageProfile::new(
            "cpp",
            &["cpp", "cc", "cxx", "hpp", "hh", "hxx"],
            tree_sitter_cpp::LANGUAGE.into(),
            include_str!("../queries/cpp.scm"),
        )
        .with_line_comment("//")
        .with_block_comment("/*", "*/")
        .with_scopes(include_str!("../queries/cpp.scopes.scm"))
        .with_imports(include_str!("../queries/cpp.imports.scm")),
    ]
}

// TypeScript ships both of its grammars: `.ts` parses with the JSX-free one, where `<T>x` is
// a type assertion, and `.tsx` with the TSX dialect, which reads the same text as markup.
// The TSX dialect appends the JSX captures to the TypeScript query and shares the scopes and
// imports queries unchanged.
fn typescript_profiles() -> [LanguageProfile; 2] {
    [
        LanguageProfile::new(
            "typescript",
            &["ts"],
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            include_str!("../queries/typescript.scm"),
        )
        .with_line_comment("//")
        .with_block_comment("/*", "*/")
        .with_scopes(include_str!("../queries/typescript.scopes.scm"))
        .with_imports(include_str!("../queries/typescript.imports.scm")),
        LanguageProfile::new(
            "typescript",
            &["tsx"],
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            concat!(
                include_str!("../queries/typescript.scm"),
                include_str!("../queries/jsx.scm")
            ),
        )
        .with_line_comment("//")
        .with_block_comment("/*", "*/")
        .with_dialect("tsx")
        .with_scopes(include_str!("../queries/typescript.scopes.scm"))
        .with_imports(include_str!("../queries/typescript.imports.scm")),
    ]
}
