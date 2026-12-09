//! The Julia grammar for tree-sitter, from tree-sitter-julia v0.25.0 (commit `e0f9dcd`).
//! crates.io carries 0.23.1, which deadhead's Julia queries do not parse against.

use tree_sitter_language::LanguageFn;

unsafe extern "C" {
    fn tree_sitter_julia() -> *const ();
}

/// The tree-sitter language of the grammar.
pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_julia) };

/// The grammar's node types, as tree-sitter generated them.
pub const NODE_TYPES: &str = include_str!("../vendor/node-types.json");
