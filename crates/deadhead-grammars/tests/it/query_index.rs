use crate::support;

use std::path::Path;

use deadhead_core::{
    CompiledLanguage, ConceptQuery, FlatTree, ParsedFile, QueryIndex, ScanRules, digest_file,
    digest_reference,
};
use deadhead_grammars::Registry;
use support::fixtures;
use support::queries;

/// Capture names in `query` outside `fixed` that no prefix in `prefixes` admits.
/// Underscore captures are predicate helpers, never read.
fn stray_captures(
    language: &tree_sitter::Language,
    query: &str,
    fixed: &[&str],
    prefixes: &[&str],
) -> Vec<String> {
    let q = tree_sitter::Query::new(language, query).unwrap();
    q.capture_names()
        .iter()
        .filter(|&&n| {
            !fixed.contains(&n) && !n.starts_with('_') && !prefixes.iter().any(|p| n.starts_with(p))
        })
        .map(|&n| n.to_owned())
        .collect()
}

#[test]
fn every_query_uses_only_known_capture_names() {
    for profile in Registry::new().profiles() {
        if let Err(e) = ConceptQuery::new(&profile.language, &profile.query) {
            panic!("{}: {e}", profile.name);
        }
    }
}

#[test]
fn every_imports_query_uses_only_known_capture_names() {
    // An imports query routes captures by name; any other capture mis-routes silently.
    let fixed = [
        "module",
        "module.name",
        "module.base",
        "module.mixin",
        "export",
        "external_root",
        "import",
        "include.path",
        "namespace",
        "namespace.name",
    ];
    for profile in Registry::new().profiles() {
        let Some(imports) = profile.imports.as_deref() else {
            continue;
        };
        let stray = stray_captures(&profile.language, imports, &fixed, &["import."]);
        assert!(stray.is_empty(), "{}: {stray:?}", profile.name);
    }
}

#[test]
fn every_fixture_indexes_with_units_in_source_order() {
    for profile in Registry::new().profiles() {
        let query = ConceptQuery::new(&profile.language, &profile.query).unwrap();
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&profile.language).unwrap();
        for file in fixtures(profile) {
            let source = std::fs::read_to_string(&file).unwrap();
            let tree = parser.parse(&source, None).unwrap();
            let flat = FlatTree::from_tree(&tree);
            let index = QueryIndex::build(
                ParsedFile {
                    tree: &tree,
                    flat: &flat,
                    source: &source,
                },
                &query,
                None,
            );
            let label = file.display();
            assert!(!index.units().is_empty(), "{label}: units");
            let lines: Vec<_> = index
                .units()
                .iter()
                .map(|u| (u.firstline(), u.lastline()))
                .collect();
            assert!(lines.is_sorted(), "{label}: unit order");
            for u in index.units() {
                let parent = flat.parent(u.node());
                assert!(
                    u.nodes().iter().all(|&n| flat.parent(n) == parent),
                    "{label}: a unit's nodes share a parent"
                );
                assert!(u.nodes().is_sorted(), "{label}: a unit's nodes are ordered");
            }
        }
    }
}

// A scan walks each file once with a language's concept, scopes and imports queries
// compiled as one. In every bundled language that walk reads what each query reads walking
// the tree alone, bound for a scanned file and unbound for a library's. A definition's
// binding keeps the first of a name, so a walk that reordered matches would move it.
#[test]
fn one_walk_reads_what_each_query_reads_alone_in_every_language() {
    for profile in Registry::new().profiles() {
        let together = CompiledLanguage::new(profile.clone()).unwrap();
        let mut imports_only = profile.clone();
        imports_only.query = "".into();
        imports_only.scopes = None;
        let imports_alone = CompiledLanguage::new(imports_only).unwrap();
        let concepts = queries::concept(&profile.language, &profile.query);
        let scopes = profile
            .scopes
            .as_deref()
            .map(|s| queries::scopes(&profile.language, s));
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&profile.language).unwrap();
        for file in fixtures(profile) {
            let label = file.display();
            let bytes = std::fs::read(&file).unwrap();
            let source = std::str::from_utf8(&bytes).unwrap();
            let tree = parser.parse(source, None).unwrap();
            let flat = FlatTree::from_tree(&tree);
            let parsed = ParsedFile {
                tree: &tree,
                flat: &flat,
                source,
            };
            let scanned = digest_file(&together, ScanRules::default(), &file, &bytes).unwrap();
            let bound = QueryIndex::build(parsed, concepts, scopes);
            assert!(*scanned.index() == bound, "{label}: bound");
            let library = digest_reference(&together, &file, &bytes).unwrap();
            let unbound = QueryIndex::build_unbound(parsed, concepts, scopes);
            assert!(*library.index() == unbound, "{label}: unbound");
            let imports = digest_file(&imports_alone, ScanRules::default(), Path::new("x"), &bytes);
            assert!(
                scanned.linkage() == imports.unwrap().linkage(),
                "{label}: imports"
            );
        }
    }
}
