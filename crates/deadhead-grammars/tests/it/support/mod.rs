//! Helpers shared by the grammar tests.

use std::path::{Path, PathBuf};

use deadhead_core::{LanguageProfile, path_extension};

/// The fixture files for `profile`'s language that carry one of its extensions, sorted, so
/// each dialect reads only its own files.
pub fn fixtures(profile: &LanguageProfile) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/corpus")
        .join(&*profile.name);
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", profile.name))
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path_extension(path).is_some_and(|ext| profile.extensions.contains(&ext.into()))
        })
        .collect();
    files.sort();
    files
}

pub mod bundled;
pub mod digests;
pub mod indexer;
pub mod libraries;
pub mod scoped;

#[path = "../../../../deadhead-core/tests/it/support/agreement.rs"]
pub mod agreement;
#[path = "../../../../deadhead-core/tests/it/support/queries.rs"]
pub mod queries;
