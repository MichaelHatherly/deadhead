//! The context every corpus pass reads: the scan's digested files, its config and rules, and
//! the corpus resolutions and graphs built once on first use and shared between passes. A
//! pass depends on this module alone; `analyze` holds the registry that runs them.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use tracing::{Span, info_span};

use crate::baseline::WithheldRank;
use crate::clones::{
    ExactClusters, ModulePlacement, PairCache, PairStores, cluster_near_duplicates_in,
    exact_clusters, rank_clones,
};
use crate::community::communities;
use crate::config::{BandPair, Config};
use crate::corpus_graph::{Adjacency, CorpusGraph, build_corpus_graph};
use crate::digest::FileDigest;
use crate::digest_cache::DigestCache;
use crate::file_graph::{FileGraph, build_file_graph};
use crate::ignore::IgnoreSet;
use crate::libraries::ReferenceIndex;
use crate::naturalness::NaturalnessCache;
use crate::placement::Reading;
use crate::report::{Finding, Location};
use crate::resolution::{ResolvedLinkage, SymbolTable, corpus_symbols, resolve_linkage};
use crate::rules::Rule;
use crate::scope::Scope;
use crate::scoring::Ranked;
use crate::test_paths::test_files;

/// What a warm caller keeps between scans of one corpus, so the corpus passes redo only what
/// an edit touched. A scan that reads it reports the same as one that does not.
#[derive(Debug, Default)]
pub struct CorpusCache {
    pub pairs: PairCache,
    pub naturalness: NaturalnessCache,
}

impl CorpusCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ends a successful scan, making what it left the next scan's starting point.
    pub fn rotate(&mut self) {
        self.pairs.rotate();
    }
}

/// What a corpus pass reads: every digested file of the scan, in corpus order, the
/// resolved config and the active rules, and the corpus resolved against itself. The
/// symbol table and the cross-file resolution are built on first use and shared, so a scan
/// pays for them once, and only when an active pass reads them.
pub struct CorpusCx<'a> {
    pub files: &'a [FileDigest],
    pub config: &'a Config,
    pub rules: &'a [Arc<dyn Rule>],
    /// The configured libraries, indexed; read by the library passes and nothing else.
    pub references: &'a [ReferenceIndex],
    /// The scan's roots, which a file's path is read below to tell a test file.
    roots: &'a [PathBuf],
    /// What an earlier scan left for the passes that read it back.
    cache: Option<&'a CorpusCache>,
    /// The on-disk cache the near-clone pass reads and writes its pairs in.
    pair_store: Option<&'a DigestCache>,
    /// The diff scope `analyze` keeps each pass's findings to, read by a pass that drops a
    /// finding in favour of another so it yields only to one the scope keeps.
    scope: Option<&'a Scope>,
    test_files: OnceLock<Vec<bool>>,
    symbols: OnceLock<SymbolTable>,
    linkage: OnceLock<ResolvedLinkage>,
    unit_graph: OnceLock<CorpusGraph>,
    communities: OnceLock<Vec<usize>>,
    within_adjacency: OnceLock<Adjacency>,
    within_communities: OnceLock<Vec<usize>>,
    file_graph: OnceLock<FileGraph>,
    module_placement: OnceLock<ModulePlacement>,
    exact_clones: OnceLock<ExactClusters>,
    near_clones: OnceLock<Vec<Finding>>,
    /// Each ranking pass's withheld rank, in the order the passes ran.
    withheld: Mutex<Vec<WithheldRank>>,
}

impl<'a> CorpusCx<'a> {
    pub fn new(files: &'a [FileDigest], config: &'a Config, rules: &'a [Arc<dyn Rule>]) -> Self {
        Self {
            files,
            config,
            rules,
            references: &[],
            roots: &[],
            cache: None,
            pair_store: None,
            scope: None,
            test_files: OnceLock::new(),
            symbols: OnceLock::new(),
            linkage: OnceLock::new(),
            unit_graph: OnceLock::new(),
            communities: OnceLock::new(),
            within_adjacency: OnceLock::new(),
            within_communities: OnceLock::new(),
            file_graph: OnceLock::new(),
            module_placement: OnceLock::new(),
            exact_clones: OnceLock::new(),
            near_clones: OnceLock::new(),
            withheld: Mutex::default(),
        }
    }

    /// This context with `references`, the libraries the scan compares against.
    #[must_use]
    pub fn with_references(mut self, references: &'a [ReferenceIndex]) -> Self {
        self.references = references;
        self
    }

    /// This context reading each file's path below `roots`, the scan's.
    #[must_use]
    pub fn with_roots(mut self, roots: &'a [PathBuf]) -> Self {
        self.roots = roots;
        self
    }

    /// The scan's roots, each file's path read below the one holding it.
    pub fn roots(&self) -> &'a [PathBuf] {
        self.roots
    }

    /// This context starting its passes from what an earlier scan left in `cache`, which a
    /// warm caller keeps across scans.
    #[must_use]
    pub fn with_cache(mut self, cache: Option<&'a CorpusCache>) -> Self {
        self.cache = cache;
        self
    }

    /// This context reading and writing the near-clone pairs in `store`, so a later process
    /// scanning the same units reads them back.
    #[must_use]
    pub fn with_pair_store(mut self, store: Option<&'a DigestCache>) -> Self {
        self.pair_store = store;
        self
    }

    /// This context deciding its passes' yields against `scope`, the one `analyze` keeps
    /// their findings to.
    #[must_use]
    pub(crate) fn with_scope(mut self, scope: Option<&'a Scope>) -> Self {
        self.scope = scope;
        self
    }

    /// Whether `f` survives the diff scope: a site on a changed line, or no scope at all.
    pub(crate) fn in_scope(&self, f: &Finding) -> bool {
        f.locations.iter().any(|l| self.in_scope_at(l))
    }

    /// Whether `l` sits on a changed line, or the scan has no scope.
    pub(crate) fn in_scope_at(&self, l: &Location) -> bool {
        self.scope.is_none_or(|s| s.contains(l))
    }

    /// The near-clone pairs an earlier scan confirmed, when a warm caller keeps them.
    pub(crate) fn pairs(&self) -> Option<&'a PairCache> {
        self.cache.map(|c| &c.pairs)
    }

    /// The naturalness models an earlier scan trained, when a warm caller keeps them.
    pub(crate) fn naturalness(&self) -> Option<&'a NaturalnessCache> {
        self.cache.map(|c| &c.naturalness)
    }

    /// Every top-level definition across the corpus.
    pub fn symbols(&self) -> &SymbolTable {
        self.symbols.get_or_init(|| {
            let _span = info_span!("symbols").entered();
            corpus_symbols(self.files)
        })
    }

    /// The corpus resolved against [`Self::symbols`].
    pub fn linkage(&self) -> &ResolvedLinkage {
        self.linkage.get_or_init(|| {
            let symbols = self.symbols();
            let _span = info_span!("linkage").entered();
            resolve_linkage(self.files, symbols, self.roots)
        })
    }

    /// A ranking pass's findings, its withheld rank kept for [`Self::withheld`].
    pub fn keep_withheld(&self, ranked: Ranked) -> Vec<Finding> {
        if let Some(w) = ranked.withheld {
            self.withheld
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(w);
        }
        ranked.findings
    }

    /// Every rank the passes run so far withheld, in the order they ran.
    pub fn withheld(&self) -> Vec<WithheldRank> {
        self.withheld
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// How a relational rule reads its scores: its `band`, the configured percentile cut, and
    /// `min_files`, the scored population under which only the band fires.
    pub fn reading(&self, band: BandPair, min_files: usize) -> Reading {
        Reading {
            band,
            cut: self.config.cut(),
            min_files,
        }
    }

    /// `cluster`'s findings under the reading of `band` and `min_files`, its withheld rank
    /// kept for [`Self::withheld`].
    pub fn rank(
        &self,
        band: BandPair,
        min_files: usize,
        cluster: impl FnOnce(&Self, &Reading) -> Ranked,
    ) -> Vec<Finding> {
        self.keep_withheld(cluster(self, &self.reading(band, min_files)))
    }

    /// The corpus unit graph over [`Self::linkage`], cross-cutting references dropped.
    pub fn unit_graph(&self) -> &CorpusGraph {
        self.unit_graph
            .get_or_init(|| self.over_linkage(info_span!("unit_graph"), build_corpus_graph))
    }

    /// `build` over the files, [`Self::symbols`] and [`Self::linkage`], inside `span`. The
    /// span is entered only once both are read, so their own spans do not nest in it.
    fn over_linkage<G>(
        &self,
        span: Span,
        build: fn(&[FileDigest], &SymbolTable, &ResolvedLinkage) -> G,
    ) -> G {
        let (symbols, linkage) = (self.symbols(), self.linkage());
        let _span = span.entered();
        build(self.files, symbols, linkage)
    }

    /// Per file, whether its path follows its language's test convention or matches one of
    /// the config's `tests` patterns.
    pub fn test_files(&self) -> &[bool] {
        self.test_files.get_or_init(|| {
            let project =
                IgnoreSet::new(self.config.tests()).expect("`tests` patterns compile at load");
            test_files(
                self.files.iter().map(|f| (f.language(), f.path())),
                self.roots,
                &project,
            )
        })
    }

    /// The community of each node of [`Self::unit_graph`] over its cross-file reading: the
    /// module the references say each unit belongs to.
    pub fn communities(&self) -> &[usize] {
        self.communities.get_or_init(|| {
            let graph = self.unit_graph();
            let _span = info_span!("communities").entered();
            graph.communities()
        })
    }

    /// [`Self::unit_graph`]'s undirected weights with each file's within-file binding links
    /// folded in, the view `:scattered` and `:low_cohesion` read.
    pub fn within_adjacency(&self) -> &Adjacency {
        self.within_adjacency.get_or_init(|| {
            let graph = self.unit_graph();
            let _span = info_span!("within_adjacency").entered();
            graph.adjacency(true)
        })
    }

    /// The community of each node of [`Self::unit_graph`] over [`Self::within_adjacency`],
    /// where a cohesive file's units settle together.
    pub fn within_communities(&self) -> &[usize] {
        self.within_communities.get_or_init(|| {
            let adjacency = self.within_adjacency();
            let _span = info_span!("within_communities").entered();
            communities(adjacency)
        })
    }

    /// The corpus file graph over [`Self::linkage`], every reference kept.
    pub fn file_graph(&self) -> &FileGraph {
        self.file_graph
            .get_or_init(|| self.over_linkage(info_span!("file_graph"), build_file_graph))
    }

    /// Where each file sits in [`Self::file_graph`]'s directory contraction and its
    /// communities, what the clone passes rank their clusters by.
    pub fn module_placement(&self) -> &ModulePlacement {
        self.module_placement.get_or_init(|| {
            let graph = self.file_graph();
            let _span = info_span!("module_placement").entered();
            ModulePlacement::new(self.files, graph)
        })
    }

    /// The maximal `:duplicate` clusters, ranked, before any diff scoping or any yield
    /// to a near pair.
    pub fn exact_clones(&self) -> impl Iterator<Item = &Finding> {
        self.exact_clusters().maximal()
    }

    /// Every exact clone cluster, ranked, the covered ones with their covers.
    pub(crate) fn exact_clusters(&self) -> &ExactClusters {
        self.exact_clones.get_or_init(|| {
            let clusters = {
                let _span = info_span!("exact_clones").entered();
                exact_clusters(self.files, self.config.clones().min_size)
            };
            if clusters.is_empty() {
                clusters
            } else {
                clusters.ranked(self.module_placement())
            }
        })
    }

    /// The `:near_duplicate` clusters, ranked, before any diff scoping.
    pub fn near_clones(&self) -> &[Finding] {
        self.near_clones.get_or_init(|| {
            let findings = {
                let _span = info_span!("near_clones").entered();
                let stores = PairStores {
                    memory: self.pairs(),
                    disk: self.pair_store,
                };
                cluster_near_duplicates_in(self.files, self.config.clones().near(), stores)
            };
            self.ranked(findings)
        })
    }

    /// `findings` ranked by [`rank_clones`], which reads the module graph only when there
    /// is a cluster to rank.
    pub(crate) fn ranked(&self, mut findings: Vec<Finding>) -> Vec<Finding> {
        if !findings.is_empty() {
            rank_clones(&mut findings, self.module_placement());
        }
        findings
    }
}

/// A pass over the whole corpus, the relational metrics no single file answers. `analyze`
/// runs a pass in [`OPT_IN_RELATIONAL`](crate::config::OPT_IN_RELATIONAL) only when its
/// `[rules]` key turns it on. A pass marks
/// its own suppressed findings from the files' directives; `analyze` scopes what it
/// returns to the diff.
pub trait CorpusPass: Send + Sync {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    use crate::digest::{CompiledLanguage, ScanRules, digest_file};
    use crate::profile::LanguageProfile;

    fn julia_digest(path: &str, source: &str) -> FileDigest {
        let profile = LanguageProfile::new(
            "julia",
            &["jl"],
            tree_sitter_julia::LANGUAGE.into(),
            include_str!("../../deadhead-grammars/queries/julia.scm"),
        )
        .with_scopes(include_str!(
            "../../deadhead-grammars/queries/julia.scopes.scm"
        ))
        .with_imports(include_str!(
            "../../deadhead-grammars/queries/julia.imports.scm"
        ));
        let language = CompiledLanguage::new(profile).unwrap();
        digest_file(
            &language,
            ScanRules::default(),
            Path::new(path),
            source.as_bytes(),
        )
        .unwrap()
    }

    // The corpus resolution is built when a pass first asks for it, then shared.
    #[test]
    fn corpus_cx_resolves_the_corpus_once_and_only_on_demand() {
        let files = [
            julia_digest("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
            julia_digest("a.jl", "helper() = 1\n"),
            julia_digest("b.jl", "f() = helper()\n"),
        ];
        let config = Config::default();
        let cx = CorpusCx::new(&files, &config, &[]);
        assert!(cx.symbols.get().is_none() && cx.linkage.get().is_none());
        let first: *const ResolvedLinkage = cx.linkage();
        assert!(cx.symbols.get().is_some());
        assert!(std::ptr::eq(first, cx.linkage()));
        assert_eq!(cx.linkage().references.len(), 1);
    }
}
