//! A language's queries compiled once per test process, then run over source after
//! source: compiling dominates indexing a small file.

use deadhead_core::{ConceptQuery, FlatTree, LanguageProfile, QueryIndex, ScopesQuery};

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
        let index = QueryIndex::build(&tree, &flat, self.query, self.scopes, source);
        (flat, index)
    }
}
