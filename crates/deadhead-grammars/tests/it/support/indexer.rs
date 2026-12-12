//! A language's queries compiled once per test process, then run over source after
//! source: compiling dominates indexing a small file.

use std::path::Path;

use deadhead_core::{
    ConceptQuery, FileView, FlatTree, GrammarSource, LanguageProfile, ParsedFile, QueryIndex,
    ScopesQuery,
};
use deadhead_grammars::Registry;
use deadhead_testkit::fixtures::fixtures;

use super::queries;

pub struct Indexer {
    parser: tree_sitter::Parser,
    query: &'static ConceptQuery,
    scopes: Option<&'static ScopesQuery>,
}

impl Indexer {
    pub fn new(profile: &LanguageProfile) -> Self {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&profile.language).unwrap();
        Self {
            parser,
            query: queries::concept(&profile.language, &profile.query),
            scopes: profile
                .scopes
                .as_deref()
                .map(|s| queries::scopes(&profile.language, s)),
        }
    }

    pub fn index(&mut self, source: &str) -> (FlatTree, QueryIndex) {
        let tree = self.parser.parse(source, None).unwrap();
        let flat = FlatTree::from_tree(&tree);
        let index = QueryIndex::build(
            ParsedFile {
                tree: &tree,
                flat: &flat,
                source,
            },
            self.query,
            self.scopes,
        );
        (flat, index)
    }
}

/// One source with its flat tree and query index.
pub struct Indexed {
    pub flat: FlatTree,
    pub index: QueryIndex,
    pub source: String,
}

impl Indexed {
    /// `source` indexed as `lang`.
    pub fn new(registry: &Registry, lang: &str, source: &str) -> Self {
        Self::of(registry.language(lang).unwrap(), source)
    }

    /// `source` indexed under `profile`.
    pub fn of(profile: &LanguageProfile, source: &str) -> Self {
        let (flat, index) = Indexer::new(profile).index(source);
        Self {
            flat,
            index,
            source: source.to_owned(),
        }
    }

    pub fn view(&self) -> FileView<'_> {
        FileView::new(&self.flat, &self.index, &self.source)
    }
}

/// Calls `check` on every fixture file of every bundled language, with an indexer for the
/// file's language.
pub fn each_fixture(mut check: impl FnMut(&mut Indexer, &Path)) {
    let registry = Registry::new();
    for profile in registry.profiles() {
        let mut indexer = Indexer::new(profile);
        for path in fixtures(profile) {
            check(&mut indexer, &path);
        }
    }
}
