//! Digesting inline sources into a corpus for the cross-file tests.

use std::fmt::Debug;
use std::path::Path;

use deadhead_core::{
    FileDigest, GrammarSource, ResolvedLinkage, ScanRules, SymbolTable, corpus_symbols,
    digest_file, resolve_linkage,
};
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
            digest_file(lang, ScanRules::default(), path, src.as_bytes()).unwrap()
        })
        .collect()
}

/// [`digest`] of `(path, source)` pairs all in `lang`.
pub fn digest_in(lang: &str, files: &[(&str, &str)]) -> Vec<FileDigest> {
    let spec: Vec<_> = files.iter().map(|&(path, src)| (lang, path, src)).collect();
    digest(&spec)
}

/// [`digest`] of Julia `(path, source)` pairs.
pub fn digest_julia(spec: &[(String, String)]) -> Vec<FileDigest> {
    let spec: Vec<_> = spec
        .iter()
        .map(|(p, s)| ("julia", p.as_str(), s.as_str()))
        .collect();
    digest(&spec)
}

/// A graph built over a corpus from its symbols and their resolved linkage.
pub type GraphBuild<G> = fn(&[FileDigest], &SymbolTable, &ResolvedLinkage) -> G;

/// `build` over `files`, resolving their symbols and linkage first.
pub fn linked<G>(files: &[FileDigest], build: GraphBuild<G>) -> G {
    let table = corpus_symbols(files);
    build(files, &table, &resolve_linkage(files, &table, &[]))
}

/// A digested corpus and a graph built over it.
pub struct Linked<G> {
    pub files: Vec<FileDigest>,
    pub graph: G,
}

impl<G> Linked<G> {
    /// [`digest`] of `spec`, and `build` over it.
    pub fn build(spec: &[(&str, &str, &str)], build: GraphBuild<G>) -> Self {
        let files = digest(spec);
        let graph = linked(&files, build);
        Self { files, graph }
    }
}

/// [`linked`] on one thread, after checking that 2, 4 and 8 threads build the same graph.
pub fn linked_at_any_thread_count<G: PartialEq + Debug + Send>(
    files: &[FileDigest],
    build: GraphBuild<G>,
) -> G {
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| linked(files, build))
    };
    let one = run(1);
    for threads in [2, 4, 8] {
        assert_eq!(run(threads), one);
    }
    one
}
