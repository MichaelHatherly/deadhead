//! Digesting inline sources into a corpus for the cross-file tests.

use std::path::Path;

use deadhead_core::{FileDigest, GrammarSource, digest_file};
use deadhead_grammars::Registry;

use super::queries;

/// Digests each `(language, path, source)` with no rules, in the order given. A file takes
/// the dialect its extension names when that is one of `language`'s, so a `.tsx` path under
/// `typescript` parses as TSX. Each dialect compiles once per test process, since compiling
/// dominates digesting a small file.
pub fn digest(files: &[(&str, &str, &str)]) -> Vec<FileDigest> {
    let registry = Registry::new();
    files
        .iter()
        .map(|&(lang, path, src)| {
            let path = Path::new(path);
            let profile = registry
                .for_path(path)
                .filter(|p| p.name == lang)
                .or_else(|| registry.language(lang))
                .unwrap();
            let lang = queries::compiled(profile.clone());
            digest_file(lang, &[], &[], path, src.as_bytes(), 0).unwrap()
        })
        .collect()
}
