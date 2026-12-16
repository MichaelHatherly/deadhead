//! A two-language [`GrammarSource`] for tests that resolve paths or profiles, with `.tsx`
//! recognised and unparseable as the shipped registry has it.

#![allow(dead_code, reason = "each test binary uses a different part")]

use std::path::Path;

use deadhead_core::{GrammarSource, LanguageProfile, path_extension};

const JULIA_QUERY: &str = include_str!("../../../../deadhead-grammars/queries/julia.scm");
const PYTHON_QUERY: &str = include_str!("../../../../deadhead-grammars/queries/python.scm");
const JULIA_SCOPES: &str = include_str!("../../../../deadhead-grammars/queries/julia.scopes.scm");
const PYTHON_SCOPES: &str = include_str!("../../../../deadhead-grammars/queries/python.scopes.scm");

#[derive(Debug)]
pub struct TestGrammars(Vec<LanguageProfile>);

impl TestGrammars {
    pub fn new() -> Self {
        Self(vec![
            LanguageProfile::new(
                "julia",
                &["jl"],
                tree_sitter_julia::LANGUAGE.into(),
                JULIA_QUERY,
            )
            .with_line_comment("#")
            .with_block_comment("#=", "=#")
            .with_scopes(JULIA_SCOPES),
            LanguageProfile::new(
                "python",
                &["py"],
                tree_sitter_python::LANGUAGE.into(),
                PYTHON_QUERY,
            )
            .with_line_comment("#")
            .with_scopes(PYTHON_SCOPES),
        ])
    }
}

impl GrammarSource for TestGrammars {
    fn language(&self, name: &str) -> Option<&LanguageProfile> {
        self.0.iter().find(|p| p.name == name)
    }

    fn dialect(&self, name: &str) -> Option<&LanguageProfile> {
        self.0.iter().find(|p| p.dialect.as_deref() == Some(name))
    }

    fn for_path(&self, path: &Path) -> Option<&LanguageProfile> {
        let ext = path_extension(path)?;
        self.0
            .iter()
            .find(|p| p.extensions.iter().any(|e| *e == ext))
    }

    fn unparseable_reason(&self, path: &Path) -> Option<&str> {
        (path_extension(path).as_deref() == Some("tsx")).then_some("no TSX grammar")
    }
}
