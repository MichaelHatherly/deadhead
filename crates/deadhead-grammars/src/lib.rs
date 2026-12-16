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
    fn language(&self, name: &str) -> Option<&LanguageProfile> {
        self.profiles.iter().find(|p| p.name == name)
    }

    fn dialect(&self, name: &str) -> Option<&LanguageProfile> {
        self.profiles
            .iter()
            .find(|p| p.dialect.as_deref() == Some(name))
    }

    fn for_path(&self, path: &Path) -> Option<&LanguageProfile> {
        let ext = path_extension(path)?;
        self.by_extension
            .get(ext.as_str())
            .map(|&i| &self.profiles[i])
    }
}

/// The bundled query `queries/<name><suffix>.scm`.
macro_rules! query {
    ($name:literal $(, $suffix:literal)?) => {
        include_str!(concat!("../queries/", $name, $($suffix,)? ".scm"))
    };
}

/// The profile of `name`, parsed by `grammar`, with its bundled scopes and imports queries
/// and the concept query `query`, `name`'s own unless given.
macro_rules! bundled {
    ($name:literal, $extensions:expr, $grammar:expr) => {
        bundled!($name, $extensions, $grammar, query!($name))
    };
    ($name:literal, $extensions:expr, $grammar:expr, $query:expr) => {
        LanguageProfile::new($name, $extensions, $grammar.into(), $query)
            .with_scopes(query!($name, ".scopes"))
            .with_imports(query!($name, ".imports"))
    };
}

// PHP is the HTML-embedding grammar, the variant the `tree_sitter_php_jll` package Dendro.jl
// loads by default. C and C++ are separate grammars with the same comment syntax and include
// model.
//
// TypeScript ships both of its grammars: `.ts` parses with the JSX-free one, where `<T>x` is
// a type assertion, and `.tsx` with the TSX dialect, which reads the same text as markup.
// The TSX dialect appends the JSX captures to the TypeScript query and shares the scopes and
// imports queries unchanged. JavaScript's one grammar parses JSX everywhere, and its JSX
// dialect reads `.jsx` with the same queries, so a band table can name component files.
fn builtin_profiles() -> Vec<LanguageProfile> {
    let cpp_extensions = ["cpp", "cc", "cxx", "hpp", "hh", "hxx"];
    let javascript = bundled!(
        "javascript",
        &["js", "mjs", "cjs"],
        tree_sitter_javascript::LANGUAGE,
        concat!(query!("javascript"), query!("jsx"))
    )
    .with_c_comments();
    let mut jsx = javascript.clone().with_dialect("jsx");
    jsx.extensions = vec!["jsx".into()];
    vec![
        LanguageProfile::new(
            "bash",
            &["sh", "bash", "zsh"],
            tree_sitter_bash::LANGUAGE.into(),
            query!("bash"),
        )
        .with_line_comment("#")
        .with_scopes(query!("bash", ".scopes")),
        bundled!("c", &["c", "h"], tree_sitter_c::LANGUAGE).with_c_comments(),
        bundled!("cpp", &cpp_extensions, tree_sitter_cpp::LANGUAGE).with_c_comments(),
        bundled!("csharp", &["cs"], tree_sitter_c_sharp::LANGUAGE).with_c_comments(),
        bundled!("elixir", &["ex", "exs"], tree_sitter_elixir::LANGUAGE).with_line_comment("#"),
        bundled!("go", &["go"], tree_sitter_go::LANGUAGE).with_c_comments(),
        bundled!("java", &["java"], tree_sitter_java::LANGUAGE).with_c_comments(),
        javascript,
        jsx,
        bundled!("julia", &["jl"], tree_sitter_julia::LANGUAGE)
            .with_line_comment("#")
            .with_block_comment("#=", "=#"),
        bundled!("lua", &["lua"], tree_sitter_lua::LANGUAGE)
            .with_line_comment("--")
            .with_block_comment("--[[", "]]"),
        bundled!("php", &["php"], tree_sitter_php::LANGUAGE_PHP)
            .with_c_comments()
            .with_line_comment("#")
            .with_file_opener("<?php"),
        bundled!("python", &["py"], tree_sitter_python::LANGUAGE).with_line_comment("#"),
        bundled!("ruby", &["rb"], tree_sitter_ruby::LANGUAGE).with_line_comment("#"),
        bundled!("rust", &["rs"], tree_sitter_rust::LANGUAGE).with_c_comments(),
        bundled!("swift", &["swift"], tree_sitter_swift::LANGUAGE).with_c_comments(),
        bundled!(
            "typescript",
            &["ts"],
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT
        )
        .with_c_comments(),
        bundled!(
            "typescript",
            &["tsx"],
            tree_sitter_typescript::LANGUAGE_TSX,
            concat!(query!("typescript"), query!("jsx"))
        )
        .with_c_comments()
        .with_dialect("tsx"),
        bundled!("zig", &["zig"], tree_sitter_zig::LANGUAGE).with_line_comment("//"),
    ]
}
