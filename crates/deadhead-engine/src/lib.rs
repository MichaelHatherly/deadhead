//! Warm incremental engine shared by the LSP server and the MCP server.
//!
//! An [`Engine`] keeps every file's digest between scans, keyed by path, the near-clone pairs
//! the last scan confirmed, keyed by what each unit's verdict reads, and the naturalness
//! models with every file's tokens. An update
//! re-digests only the files whose bytes or digest key changed, then reruns the corpus
//! stages over every digest and returns the whole finding set: percentiles and graphs are
//! corpus-wide, so one edit can move findings in files it never touched. An update that
//! changes nothing the stages read keeps the last finding set. Given the request's on-disk
//! digest cache, a file the engine holds no digest for is read back from it before it is
//! digested, so a cold start costs what reading the cache does.
//!
//! An editor's unsaved text is an overlay: while one is set for a path, the engine reads it
//! in place of the file's bytes, and never writes its digest to the on-disk cache, where
//! every pause in typing would leave an entry.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use deadhead_core::{
    Analysis, AnalyzeError, AnalyzeRequest, Config, CorpusCache, DigestCache, DigestSource,
    FileDigest, Focus, GrammarSource, Granularity, GraphKind, GraphRequest, PreparedScan,
    QueryCache, Repository, ScanInputs, ScriptHost, mermaid_digests, prepare_scan,
};
use rayon::prelude::*;

mod environment;
mod host;
pub mod space;

pub use environment::Environment;
pub use host::TrustHost;
pub use space::{Deepest, Evidence, Explained, GraphArgs, Job, LineCost, Space, Unranked};

/// A long-lived analyser over one request's roots.
pub struct Engine<'a, G> {
    request: AnalyzeRequest<'a>,
    grammars: G,
    pool: Option<rayon::ThreadPool>,
    /// Every digest the last update read, by the path the scan collected it under. A
    /// digest carries its content hash and the rest of its key.
    digests: HashMap<PathBuf, FileDigest>,
    /// The active rules' names when the digests were taken, which their readings are
    /// indexed by.
    rule_names: Vec<String>,
    cache: CorpusCache,
    /// Unsaved text standing in for a file's bytes, by path.
    overlays: HashMap<PathBuf, Arc<[u8]>>,
    /// Paths whose overlay was set or cleared since the last successful update.
    dirty: HashSet<PathBuf>,
    /// What the last scored update read besides its digests, `None` when the next update
    /// must score whatever it finds.
    inputs: Option<ScanInputs>,
    /// The config the last successful update resolved.
    config: Option<Config>,
    /// The base the last successful update scoped its findings to.
    scored_base: Option<String>,
    analysis: Analysis,
    digested: usize,
    loaded: usize,
    scans: usize,
    queries: QueryCache,
}

/// Which of the scan's graphs to draw and how, as `deadhead graph`'s flags name it.
#[derive(Clone, Debug)]
pub struct Diagram {
    pub kind: GraphKind,
    pub granularity: Granularity,
    pub focus: Focus,
    pub context: usize,
}

/// What an engine has done over its life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Files parsed and digested.
    pub digests: usize,
    /// Files whose digest was read back from the request's on-disk digest cache.
    pub loaded: usize,
    /// Near-clone LCS lengths measured.
    pub lcs_evaluations: usize,
    /// Distinct near-clone units queried against the corpus, rather than kept with their
    /// pairs from the last update.
    pub near_queries: usize,
    /// Files tokenised for the naturalness models, rather than kept with their tokens from
    /// the last update.
    pub tokenised: usize,
    /// Updates that ran the corpus stages, rather than keeping the last analysis because
    /// nothing they read had changed.
    pub scans: usize,
    /// Language profiles compiled across updates.
    pub query_compilations: usize,
}

impl<'a, G: GrammarSource + Send + Sync> Engine<'a, G> {
    /// An engine over `request`, holding nothing until the first [`Self::update`]. The
    /// request's `threads` sizes a pool the engine keeps for its life.
    pub fn new(request: AnalyzeRequest<'a>, grammars: G) -> Result<Self, AnalyzeError> {
        let pool = match request.threads {
            Some(n) => Some(rayon::ThreadPoolBuilder::new().num_threads(n).build()?),
            None => None,
        };
        Ok(Self {
            request,
            grammars,
            pool,
            digests: HashMap::new(),
            rule_names: Vec::new(),
            cache: CorpusCache::new(),
            overlays: HashMap::new(),
            dirty: HashSet::new(),
            inputs: None,
            config: None,
            scored_base: None,
            analysis: Analysis::default(),
            digested: 0,
            loaded: 0,
            scans: 0,
            queries: QueryCache::default(),
        })
    }

    /// Rescans after the files at `changed` were edited, added or removed, and returns
    /// every finding. `changed` names paths as the scan collects them, under the request's
    /// roots; a file not named keeps its digest unread unless the config, a query or a
    /// script it was digested under changed. The config, the corpus listing and the scripts
    /// are resolved afresh each time, so a config edit needs no path named. When no digest
    /// and nothing else the corpus stages read has changed, the last analysis stands
    /// without running them. On an error the engine keeps the state of its last successful
    /// update.
    pub fn update(&mut self, changed: &[PathBuf]) -> Result<&Analysis, AnalyzeError> {
        let pool = self.pool.take();
        let result = match &pool {
            Some(pool) => pool.install(|| self.rescan(changed)),
            None => self.rescan(changed),
        };
        self.pool = pool;
        result?;
        Ok(&self.analysis)
    }

    /// Reads `text` in place of the bytes at `path` from the next update, or with `None` the
    /// file on disk again. `path` is spelled as the scan collects it.
    pub fn set_overlay(&mut self, path: PathBuf, text: Option<Arc<[u8]>>) {
        match text {
            Some(text) => self.overlays.insert(path.clone(), text),
            None => self.overlays.remove(&path),
        };
        self.dirty.insert(path);
    }

    /// The source the last successful update analysed for `path`, overlay or file.
    pub fn source(&self, path: &Path) -> Option<&str> {
        self.digests.get(path).map(FileDigest::source)
    }

    /// One of the scan's graphs over the files as they stand, overlays included, as
    /// [`deadhead_core::mermaid`] draws it over `roots`, or over the request's roots when
    /// `None`. A root names a directory or file under the request's roots, spelled as the
    /// scan collects paths. The files drawn are those the request's scan reads under `roots`,
    /// so the request's ignore patterns and `.gitattributes` apply as they do to an update.
    /// Files whose bytes and key are unchanged since the last update are not read again;
    /// nothing drawn is kept.
    pub fn mermaid(
        &self,
        diagram: &Diagram,
        roots: Option<&[PathBuf]>,
    ) -> Result<String, AnalyzeError> {
        let scopes = roots.unwrap_or(&self.request.roots);
        let draw = || {
            let mut scan = prepare_scan(&self.request, &self.grammars, &mut self.queries.clone())?;
            if let Some(roots) = roots {
                scan.retain_under(roots);
            }
            let files = self.refreshed(&scan, &self.reusable(&scan), &[])?;
            let request = GraphRequest {
                scan: self.request.clone(),
                kind: diagram.kind.clone(),
                granularity: diagram.granularity,
                focus: diagram.focus,
                context: diagram.context,
            };
            let files = files.into_iter().map(|(f, _)| f).collect();
            mermaid_digests(&request, &self.grammars, scan, files, scopes)
        };
        match &self.pool {
            Some(pool) => pool.install(draw),
            None => draw(),
        }
    }

    /// The digest the last successful update kept for `path`, spelled as the scan collects
    /// it.
    pub fn digest(&self, path: &Path) -> Option<&FileDigest> {
        self.digests.get(path)
    }

    /// The language the last successful update read `path` in, spelled as the scan
    /// collects it.
    pub fn language(&self, path: &Path) -> Option<&str> {
        self.digests.get(path).map(FileDigest::language)
    }

    /// The findings of the last successful update.
    pub fn analysis(&self) -> &Analysis {
        &self.analysis
    }

    /// The config the last successful update resolved, `None` before the first.
    pub fn config(&self) -> Option<&Config> {
        self.config.as_ref()
    }

    /// The repository the request reads, if any.
    pub fn repository(&self) -> Option<&'a dyn Repository> {
        self.request.repository
    }

    /// Every path the last successful update digested, sorted. Naming them all to
    /// [`Self::update`] reads every file again, which a frontend with no file watcher does
    /// to catch edits made behind its back; a file whose bytes hash the same keeps its
    /// digest.
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self.digests.keys().cloned().collect();
        paths.sort();
        paths
    }

    /// Scopes the findings of the next update to the lines changed since the git ref `base`,
    /// or with `None` reports the whole corpus again.
    pub fn set_base(&mut self, base: Option<String>) {
        if self.request.base != base {
            self.request.base = base;
            self.inputs = None;
        }
    }

    /// The git ref the findings of the last successful update are scoped to, which differs
    /// from the one [`Self::set_base`] named until an update under it succeeds.
    pub fn scored_base(&self) -> Option<&str> {
        self.scored_base.as_deref()
    }

    /// Runs the config's scripted rules and passes through `scripts` from the next update,
    /// as a frontend does when the trust store changes.
    pub fn set_scripts(&mut self, scripts: Option<&'a dyn ScriptHost>) {
        self.request.scripts = scripts;
        self.inputs = None;
    }

    pub fn stats(&self) -> Stats {
        Stats {
            digests: self.digested,
            loaded: self.loaded,
            lcs_evaluations: self.cache.pairs.evaluations(),
            near_queries: self.cache.pairs.queries(),
            tokenised: self.cache.naturalness.tokenised(),
            scans: self.scans,
            query_compilations: self.queries.compilations(),
        }
    }

    /// The digests a scan may keep: none when the active rules changed, since measures are
    /// indexed by rule order.
    fn reusable(&self, scan: &PreparedScan) -> Reusable<'_> {
        let names = scan.rules().iter().map(|r| r.name());
        if names.eq(self.rule_names.iter().map(String::as_str)) {
            Reusable(Some(&self.digests))
        } else {
            Reusable(None)
        }
    }

    /// Every file of `scan`'s digest and how it was come by, reading the paths in
    /// `changed` and those whose overlay moved.
    fn refreshed(
        &self,
        scan: &PreparedScan,
        reusable: &Reusable<'_>,
        changed: &[PathBuf],
    ) -> Result<Vec<(FileDigest, Refreshed)>, AnalyzeError> {
        let changed: HashSet<&Path> = changed
            .iter()
            .chain(&self.dirty)
            .map(PathBuf::as_path)
            .collect();
        let sources = Sources {
            changed: &changed,
            overlays: &self.overlays,
            cache: self.request.digest_cache,
        };
        let results: Vec<Result<(FileDigest, Refreshed), AnalyzeError>> = (0..scan.len())
            .into_par_iter()
            .map(|i| refresh(scan, i, reusable.get(scan.path(i)), &sources))
            .collect();
        results.into_iter().collect()
    }

    fn rescan(&mut self, changed: &[PathBuf]) -> Result<(), AnalyzeError> {
        let scan = prepare_scan(&self.request, &self.grammars, &mut self.queries)?;
        let rule_names: Vec<String> = scan.rules().iter().map(|r| r.name().to_owned()).collect();
        let refreshed = self.refreshed(&scan, &self.reusable(&scan), changed)?;
        let config = scan.config().clone();
        let count = |how: Refreshed| refreshed.iter().filter(|(_, r)| *r == how).count();
        let (digested, loaded) = (count(Refreshed::Digested), count(Refreshed::Loaded));
        let inputs = (!scan.reads_outside_corpus(&self.request)).then(|| scan.inputs());
        if digested + loaded == 0 && inputs.is_some() && inputs == self.inputs {
            self.dirty.clear();
            self.config = Some(config);
            self.scored_base.clone_from(&self.request.base);
            return Ok(());
        }
        let files: Vec<FileDigest> = refreshed.into_iter().map(|(f, _)| f).collect();
        let analysis =
            scan.analyze_digests(&self.request, &self.grammars, &files, Some(&self.cache))?;
        self.cache.rotate();
        self.digests = files
            .into_iter()
            .map(|f| (f.path().to_owned(), f))
            .collect();
        self.rule_names = rule_names;
        self.dirty.clear();
        self.inputs = inputs;
        self.config = Some(config);
        self.scored_base.clone_from(&self.request.base);
        self.analysis = analysis;
        self.digested += digested;
        self.loaded += loaded;
        self.scans += 1;
        Ok(())
    }
}

/// How an update came by a file's digest.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refreshed {
    Kept,
    Loaded,
    Digested,
}

/// The kept digests a scan may reuse, `None` when it may reuse none.
struct Reusable<'a>(Option<&'a HashMap<PathBuf, FileDigest>>);

impl Reusable<'_> {
    fn get(&self, path: &Path) -> Option<&FileDigest> {
        self.0.and_then(|digests| digests.get(path))
    }
}

/// Where an update reads a file from: the paths it must read afresh, the unsaved text that
/// stands in for some, and the on-disk digest cache.
struct Sources<'a> {
    changed: &'a HashSet<&'a Path>,
    overlays: &'a HashMap<PathBuf, Arc<[u8]>>,
    cache: Option<&'a DigestCache>,
}

/// The `file`th file's digest under `scan`, and how it was come by: `old` when its key still
/// holds, read only when the path is named as changed, else from the cache, else digested.
/// An overlay's text is read in place of the file and digested without the cache.
fn refresh(
    scan: &PreparedScan,
    file: usize,
    old: Option<&FileDigest>,
    sources: &Sources<'_>,
) -> Result<(FileDigest, Refreshed), AnalyzeError> {
    let path = scan.path(file);
    if let Some(old) = old
        && !sources.changed.contains(path)
        && *old.key() == scan.key(file, old.hash())
    {
        return Ok((old.clone(), Refreshed::Kept));
    }
    let (bytes, cache) = current_bytes(scan, file, sources)?;
    if let Some(old) = old
        && *old.key() == scan.key(file, blake3::hash(&bytes))
    {
        return Ok((old.clone(), Refreshed::Kept));
    }
    let (digest, source) = scan.load_or_digest(file, &bytes, cache)?;
    let how = match source {
        DigestSource::Cache => Refreshed::Loaded,
        DigestSource::Parse => Refreshed::Digested,
    };
    Ok((digest, how))
}

/// The `file`th file's text, its overlay's when it has one, else read from disk, and the
/// digest cache its digest may come from, none for an overlay.
fn current_bytes<'a>(
    scan: &PreparedScan,
    file: usize,
    sources: &Sources<'a>,
) -> Result<(Vec<u8>, Option<&'a DigestCache>), AnalyzeError> {
    match sources.overlays.get(scan.path(file)) {
        Some(text) => Ok((text.to_vec(), None)),
        None => Ok((scan.read(file)?, sources.cache)),
    }
}
