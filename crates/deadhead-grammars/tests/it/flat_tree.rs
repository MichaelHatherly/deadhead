use crate::support;
use crate::support::agreement;

use agreement::assert_agrees;
use deadhead_core::FlatTree;
use deadhead_grammars::Registry;
use support::fixtures;

#[test]
fn flat_tree_agrees_with_the_native_tree_in_every_language() {
    for profile in Registry::new().profiles() {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&profile.language).unwrap();
        let files = fixtures(profile);
        assert!(!files.is_empty(), "{} has a fixture", profile.name);
        for file in files {
            let source = std::fs::read_to_string(&file).unwrap();
            let tree = parser.parse(&source, None).unwrap();
            let flat = FlatTree::from_tree(&tree);
            assert_agrees(&flat, &tree, &file.display().to_string());
        }
    }
}
