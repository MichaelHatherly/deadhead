//! The fixture corpus the grammar tests own, read by the tests of other crates too.

use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{LanguageProfile, path_extension};

/// The fixture corpus of every bundled language, one directory per language.
pub fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-grammars/tests/fixtures/corpus")
}

/// The fixture files of `language` that carry one of `extensions`, sorted, so each dialect
/// reads only its own files.
pub fn fixture_paths(language: &str, extensions: &[impl AsRef<str>]) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(corpus_dir().join(language))
        .unwrap_or_else(|e| panic!("{language}: {e}"))
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path_extension(path).is_some_and(|ext| extensions.iter().any(|e| e.as_ref() == ext))
        })
        .collect();
    files.sort();
    files
}

/// [`fixture_paths`] for `profile`'s language and extensions.
pub fn fixtures(profile: &LanguageProfile) -> Vec<PathBuf> {
    fixture_paths(&profile.name, &profile.extensions)
}

/// Each of [`fixture_paths`] with its bytes.
pub fn fixture_sources(language: &str, extensions: &[impl AsRef<str>]) -> Vec<(PathBuf, Vec<u8>)> {
    fixture_paths(language, extensions)
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}
