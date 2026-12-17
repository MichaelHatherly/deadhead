//! Reference corpora: source a scan reads to compare the project against and never scores.
//! A library enters nothing but its own index, so a dependency ten times the project's size
//! neither moves the percentile nor fills the report with code nobody can edit.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use rayon::prelude::*;
use serde::Serialize;

mod exact;
mod finding;
mod near;

pub use exact::{LibraryDuplicates, cluster_library_duplicates};
pub use finding::{DEFAULT_LIBRARY_GATE_COVERAGE, LIBRARY_EVIDENCE_MAX};
pub use near::{
    CROSS_BANDS, DEFAULT_LIBRARY_THRESHOLD, LibraryNearDuplicates, cluster_library_near_duplicates,
};

use crate::analyze::{AnalyzeError, CompiledSet};
use crate::clones::{anchor_floor, histogram_of, subtree_nodes, unit_subtrees};
use crate::config::{CloneThresholds, Config};
use crate::corpus::CorpusWalk;
use crate::corpus_cx::CorpusCx;
use crate::digest::{FileDigest, digest_reference};
use crate::flat_tree::NodeId;
use crate::generated::SourceLimits;
use crate::ignore::IgnoreSet;
use crate::linkage::{CorpusPaths, linkage};
use crate::profile::GrammarSource;
use crate::reference_cache::{ReferenceCache, load_reference, reference_key, store_reference};
use crate::report::{Finding, Location};
use crate::resolution::{DeclaredLinkage, SymbolTable, corpus_symbols, public_surface};
use crate::rules::relational;

/// Directory names that name a package's sources rather than the package, so a library
/// pointed at `dep/src` reads as `dep`. One level only: no rule stripping version slugs is
/// right across ecosystems, so a depot path is named in the config instead.
const SOURCE_DIR_NAMES: [&str; 4] = ["src", "lib", "source", "sources"];

/// Why a library cannot be built from its roots.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LibraryError {
    #[error("a library needs at least one root")]
    NoRoots,
    #[error("library root is not a directory: {}", path.display())]
    NotADirectory { path: PathBuf },
}

/// A reference corpus. `roots` are absolute directories; `ignore` holds gitignore-style
/// patterns as a scan's own ignore does. The name is display only: nothing keys on it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Library {
    name: String,
    roots: Vec<PathBuf>,
    ignore: Vec<String>,
}

impl Library {
    /// A library over `roots`, each expanded (`~`), made absolute against the process
    /// directory and checked to be a directory: a library that quietly resolves to nothing
    /// turns the gate off.
    pub fn new(
        name: impl Into<String>,
        roots: &[impl AsRef<Path>],
        ignore: Vec<String>,
    ) -> Result<Self, LibraryError> {
        Ok(Self {
            name: name.into(),
            roots: library_roots(roots)?,
            ignore,
        })
    }

    /// A library named after its first root: the root's own name, or its parent's when the
    /// root is a conventional source directory.
    pub fn from_roots(
        roots: &[impl AsRef<Path>],
        ignore: Vec<String>,
    ) -> Result<Self, LibraryError> {
        let roots = library_roots(roots)?;
        Ok(Self {
            name: derived_name(&roots[0]),
            roots,
            ignore,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    pub fn ignore(&self) -> &[String] {
        &self.ignore
    }
}

fn derived_name(root: &Path) -> String {
    let base = file_name(root);
    if !SOURCE_DIR_NAMES.contains(&base.to_lowercase().as_str()) {
        return base;
    }
    let parent = root.parent().map_or_default(file_name);
    if parent.is_empty() { base } else { parent }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned())
}

fn library_roots(roots: &[impl AsRef<Path>]) -> Result<Vec<PathBuf>, LibraryError> {
    if roots.is_empty() {
        return Err(LibraryError::NoRoots);
    }
    roots
        .iter()
        .map(|p| {
            let p = p.as_ref();
            let resolved = std::path::absolute(expand_home(p))
                .map_or_else(|_| p.to_owned(), |abs| normalize(&abs));
            if resolved.is_dir() {
                Ok(resolved)
            } else {
                Err(LibraryError::NotADirectory { path: p.to_owned() })
            }
        })
        .collect()
}

/// `path` with a leading `~` replaced by the home directory, when one is known.
pub(crate) fn expand_home(path: &Path) -> PathBuf {
    let Ok(rest) = path.strip_prefix("~") else {
        return path.to_owned();
    };
    match std::env::var_os("HOME") {
        Some(home) => Path::new(&home).join(rest),
        None => path.to_owned(),
    }
}

/// `path` with `.` dropped and each `..` folding the component before it, without touching
/// the filesystem.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// What the near pass compares against a library. `Unit` compares whole functions on both
/// sides; `Anchor` compares every anchor, which is what finds a library function's shape
/// appearing, edited, inside a larger function of the project's. Measured over five
/// projects in Dendro.jl, the wider grain proposes three to four times the candidate pairs
/// for four to twenty percent more findings in a population that never gates, so it is off
/// by default and a project opts in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub enum LibraryGrain {
    #[default]
    Unit,
    Anchor,
}

/// One indexed subtree of a library: what the exact join needs, what a label names, and
/// nothing that could turn a library site into a `Location`. `sequence` and `histogram`
/// carry the near-miss features, filled for whole functions at the `Unit` grain and for
/// every anchor at `Anchor`. `file` is relative to the library root it was found under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefAnchor {
    pub language: String,
    pub hash: u64,
    pub size: usize,
    pub sequence: Vec<u64>,
    /// Node-type counts, sorted by type.
    pub histogram: Vec<(String, u32)>,
    pub whole_unit: bool,
    /// The top-level definition enclosing the anchor, empty in top-level code.
    pub symbol: String,
    pub public: bool,
    pub file: String,
    pub line: usize,
}

/// One [`Library`] parsed and indexed: its display name, every anchor it holds, the
/// lookup the exact join reads, the whole-function anchors, and the grain it was built at,
/// which decides how many anchors carry near-miss features. Read and never scored.
///
/// The lookup and the unit list are functions of the anchors, built by [`Self::new`], so a
/// decoded cache entry cannot hold a table that disagrees with the anchors it indexes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceIndex {
    library: String,
    by_hash: HashMap<String, HashMap<u64, Vec<usize>>>,
    anchors: Vec<RefAnchor>,
    units: Vec<usize>,
    grain: LibraryGrain,
}

impl ReferenceIndex {
    pub fn new(library: impl Into<String>, anchors: Vec<RefAnchor>, grain: LibraryGrain) -> Self {
        let mut by_hash: HashMap<String, HashMap<u64, Vec<usize>>> = HashMap::new();
        let mut units = Vec::new();
        for (i, a) in anchors.iter().enumerate() {
            by_hash
                .entry(a.language.clone())
                .or_default()
                .entry(a.hash)
                .or_default()
                .push(i);
            if a.whole_unit {
                units.push(i);
            }
        }
        Self {
            library: library.into(),
            by_hash,
            anchors,
            units,
            grain,
        }
    }

    pub fn library(&self) -> &str {
        &self.library
    }

    pub fn anchors(&self) -> &[RefAnchor] {
        &self.anchors
    }

    /// The indices of the whole-function anchors, in anchor order.
    pub fn units(&self) -> &[usize] {
        &self.units
    }

    pub fn grain(&self) -> LibraryGrain {
        self.grain
    }

    /// The indices of the anchors whose shape is `hash` in `language`, in anchor order.
    pub fn matching(&self, language: &str, hash: u64) -> &[usize] {
        self.by_hash
            .get(language)
            .and_then(|m| m.get(&hash))
            .map_or(&[], Vec::as_slice)
    }

    /// The anchors the near pass compares: whole functions, or every anchor at the wider
    /// grain.
    pub fn near_candidates(&self) -> Box<dyn Iterator<Item = &RefAnchor> + '_> {
        match self.grain {
            LibraryGrain::Unit => Box::new(self.units.iter().map(|&i| &self.anchors[i])),
            LibraryGrain::Anchor => Box::new(self.anchors.iter()),
        }
    }
}

/// How a library is indexed: the clone floor an anchor clears, the grain, the scanned
/// files, canonicalised, which a library never indexes, and the directory indices are
/// cached in, `None` for no cache.
#[derive(Clone, Copy, Debug)]
pub struct IndexOptions<'a> {
    pub min_size: usize,
    pub grain: LibraryGrain,
    pub exclude: &'a HashSet<PathBuf>,
    pub cache: Option<&'a Path>,
}

/// Parses `library`'s roots and indexes every anchor in them: whole functions and the
/// blocks inside them, at the floors [`anchor_floor`] sets, each attributed to the
/// top-level definition enclosing it and to that definition's publicness in the library.
/// Indexing blocks as well as functions is what makes partial duplication fall out of the
/// exact join, and what makes the project side's maximality filter sound.
///
/// A library file is digested by [`digest_reference`]: no rule, no directive and no
/// binding resolution, since it is never scored. A file in `options.exclude` is dropped,
/// so a library pointed at the project's own source does not report every function as a
/// duplicate of itself.
///
/// With `options.cache` the index is memoised on disk under a key [`reference_key`] reads
/// off the library's files, so an unchanged dependency set is parsed once. Indexing is the
/// dominant cost of a cross-corpus scan, and the cache is what keeps it usable in CI.
pub fn reference_index(
    library: &Library,
    profiles: &impl GrammarSource,
    options: &IndexOptions<'_>,
) -> Result<ReferenceIndex, AnalyzeError> {
    let paths = library_paths(library, profiles, options.exclude)?;
    index_paths(library, &paths, profiles, options)
}

/// [`reference_index`] over `library`'s already collected `paths`.
fn index_paths(
    library: &Library,
    paths: &[PathBuf],
    profiles: &impl GrammarSource,
    options: &IndexOptions<'_>,
) -> Result<ReferenceIndex, AnalyzeError> {
    let cached = options
        .cache
        .map(|dir| (dir, reference_key(library, paths, options, profiles)));
    if let Some((dir, key)) = &cached
        // The key covers the grain; the field is checked too, since an index of the wrong
        // grain reports nothing rather than failing.
        && let Some(hit) = load_reference(dir, key).filter(|i| i.grain() == options.grain)
    {
        return Ok(hit);
    }
    let files = digest_library(paths, profiles)?;
    let index = build_reference_index(library, &files, options);
    if let Some((dir, key)) = cached {
        store_reference(dir, &key, &index);
    }
    Ok(index)
}

/// A library that holds no file in a language the scanned corpus holds, so neither library
/// pass can report against it. A warning rather than an error, since a polyglot repository
/// can declare a library for one language and scan a directory holding only another.
/// `scanned` counts the library's files in a scanned language that the scan reads as corpus
/// files, which the index leaves out so no file matches itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmptyLibrary {
    pub library: String,
    pub roots: Vec<PathBuf>,
    pub scanned: usize,
}

impl fmt::Display for EmptyLibrary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let roots: Vec<String> = self.roots.iter().map(|r| r.display().to_string()).collect();
        let roots = roots.join(", ");
        if self.scanned > 0 {
            return write!(
                f,
                "library `{}` has its {} file(s) in a language this scan reads also scanned as \
                 the corpus, so nothing is compared against it (roots: {roots})",
                self.library, self.scanned
            );
        }
        write!(
            f,
            "library `{}` holds no file in a language this scan reads, so nothing is compared \
             against it (roots: {roots})",
            self.library
        )
    }
}

/// The libraries [`reference_indices`] indexed, and those that held nothing to compare.
#[derive(Debug, Default)]
pub struct LibraryIndices {
    pub indices: Vec<ReferenceIndex>,
    pub empty: Vec<EmptyLibrary>,
}

/// The corpus a scan reads the libraries against: its files, which no library indexes, and
/// the languages they hold.
pub struct ScannedCorpus<'a> {
    pub paths: &'a [PathBuf],
    pub languages: BTreeSet<&'a str>,
}

/// One [`ReferenceIndex`] per library `config` names, with the `scanned` files excluded
/// from each, and each library holding no file in one of the scanned languages. Empty
/// when no library is configured, or when `[rules]` turned both library passes off:
/// indexing is the dominant cost of a cross-corpus scan, so a project running neither pass
/// pays none of it.
pub fn reference_indices(
    config: &Config,
    scanned: &ScannedCorpus<'_>,
    profiles: &impl GrammarSource,
    cache: &ReferenceCache,
) -> Result<LibraryIndices, AnalyzeError> {
    let running = config.rule_enabled(relational::LIBRARY_DUPLICATE, true)
        || config.rule_enabled(relational::LIBRARY_NEAR_DUPLICATE, true);
    if !running || config.libraries().is_empty() {
        return Ok(LibraryIndices::default());
    }
    let exclude: HashSet<PathBuf> = scanned
        .paths
        .iter()
        .filter_map(|p| dunce::canonicalize(p).ok())
        .collect();
    let dir = cache.dir();
    let options = IndexOptions {
        min_size: config.clones().min_size,
        grain: library_grain(config.clones()),
        exclude: &exclude,
        cache: dir.as_deref(),
    };
    let mut out = LibraryIndices::default();
    for library in config.libraries() {
        let paths = library_paths(library, profiles, options.exclude)?;
        let in_scan = |p: &PathBuf| {
            profiles
                .for_path(p)
                .is_some_and(|l| scanned.languages.contains(&*l.name))
        };
        if !paths.iter().any(in_scan) {
            let all = library_paths(library, profiles, &HashSet::new())?;
            out.empty.push(EmptyLibrary {
                library: library.name().to_owned(),
                roots: library.roots().to_vec(),
                scanned: all.iter().filter(|p| in_scan(p)).count(),
            });
        }
        out.indices
            .push(index_paths(library, &paths, profiles, &options)?);
    }
    Ok(out)
}

/// Whether the library pass reporting `rule` has anything to do: a library configured and
/// the rule on, as both are by default.
pub(crate) fn library_pass_runs(cx: &CorpusCx<'_>, rule: &str) -> bool {
    !cx.references.is_empty() && cx.config.rule_enabled(rule, true)
}

/// `cluster`'s findings over `cx` when the library pass reporting `rule` runs, else none.
pub(crate) fn run_library_pass(
    cx: &CorpusCx<'_>,
    rule: &str,
    cluster: fn(&CorpusCx<'_>) -> Vec<Finding>,
) -> Vec<Finding> {
    if library_pass_runs(cx, rule) {
        cluster(cx)
    } else {
        Vec::new()
    }
}

/// What both library passes match the project against: the indexed libraries and the clone
/// thresholds of `cx`, whose diff scope a site must fall in to stand for the regions inside
/// it.
#[derive(Clone, Copy)]
pub(crate) struct LibraryScan<'a> {
    pub references: &'a [ReferenceIndex],
    pub clones: &'a CloneThresholds,
    cx: &'a CorpusCx<'a>,
}

impl<'a> LibraryScan<'a> {
    pub(crate) fn new(cx: &'a CorpusCx<'a>) -> Self {
        Self {
            references: cx.references,
            clones: cx.config.clones(),
            cx,
        }
    }

    /// Whether the site `l` falls in the diff scope.
    pub(crate) fn kept(&self, l: &Location) -> bool {
        self.cx.in_scope_at(l)
    }
}

/// The grain the near pass and the index it reads agree on, resolved in one place so a
/// config that widens one cannot leave the other narrow.
pub(crate) fn library_grain(clones: &CloneThresholds) -> LibraryGrain {
    if clones.library_anchor_grain {
        LibraryGrain::Anchor
    } else {
        LibraryGrain::Unit
    }
}

/// The files of `library` a scan indexes, in collection order. Git's ignore rules are not
/// read: a library's own `.gitignore` often names what its release ships, such as built
/// output.
fn library_paths(
    library: &Library,
    profiles: &impl GrammarSource,
    exclude: &HashSet<PathBuf>,
) -> Result<Vec<PathBuf>, AnalyzeError> {
    let ignore = IgnoreSet::new(library.ignore())?;
    let limits = SourceLimits::default();
    let mut paths = CorpusWalk::new(&ignore, &limits, profiles)
        .collect(library.roots())?
        .files;
    paths.retain(|p| dunce::canonicalize(p).map_or(true, |real| !exclude.contains(&real)));
    Ok(paths)
}

/// Each library file digested for comparison, each language's queries compiled once.
fn digest_library(
    paths: &[PathBuf],
    profiles: &impl GrammarSource,
) -> Result<Vec<FileDigest>, AnalyzeError> {
    let mut compiled = CompiledSet::default();
    let mut entries = Vec::new();
    for path in paths {
        let Some(profile) = profiles.for_path(path) else {
            continue;
        };
        entries.push((path, compiled.slot(profile)?));
    }
    let languages = compiled.languages;
    let results: Vec<Result<FileDigest, AnalyzeError>> = entries
        .par_iter()
        .map(|&(path, slot)| {
            let bytes = fs::read(path).map_err(|error| AnalyzeError::Read {
                path: path.clone(),
                error,
            })?;
            Ok(digest_reference(&languages[slot], path, &bytes)?)
        })
        .collect();
    results.into_iter().collect()
}

fn build_reference_index(
    library: &Library,
    files: &[FileDigest],
    options: &IndexOptions<'_>,
) -> ReferenceIndex {
    let publicness = Publicness::read(files, &library.roots);
    let anchors: Vec<Vec<RefAnchor>> = files
        .par_iter()
        .enumerate()
        .map(|(i, f)| publicness.file_anchors(i, f, library, options))
        .collect();
    ReferenceIndex::new(library.name(), anchors.concat(), options.grain)
}

/// Whether each library definition is part of that library's public API, and each file's
/// top-level definitions by the byte span of their unit, what an anchor is attributed
/// through. Only as much of the corpus resolution as publicness needs: nothing here asks
/// what the library references.
///
/// A definition in a language with no linkage reads as private. `:unreferenced` reads it
/// as public, the safe direction where an unverifiable definition must not be called dead.
/// Here public is what promotes a finding into the gate, so the safe direction is the
/// other one, and nothing gates on a guess.
struct Publicness {
    table: SymbolTable,
    public: Vec<bool>,
    ranges: Vec<Vec<(Range<usize>, usize)>>,
}

impl Publicness {
    fn read(files: &[FileDigest], roots: &[PathBuf]) -> Self {
        let table = corpus_symbols(files);
        let surface = public_surface(
            files,
            &DeclaredLinkage::new(files, &CorpusPaths::from_files(files, roots)),
        );
        let ranges = table.unit_spans(files);
        let public = table
            .defs
            .iter()
            .map(|d| {
                linkage(files[d.file].language())
                    .is_some_and(|l| (l.is_public)(d, &surface[d.file]))
            })
            .collect();
        Self {
            table,
            public,
            ranges,
        }
    }

    /// The anchors of library file `fi`, `f`, unit by unit and each unit's in pre-order.
    fn file_anchors(
        &self,
        fi: usize,
        f: &FileDigest,
        library: &Library,
        options: &IndexOptions<'_>,
    ) -> Vec<RefAnchor> {
        let view = f.view();
        let shown = root_relative(f.path(), library.roots());
        let hashes = f.subtrees();
        let mut out = Vec::new();
        for unit in view.units() {
            let st = unit_subtrees(&view, unit);
            for &node in &st {
                let size = hashes.size(node);
                if anchor_floor(&view, node, options.min_size).is_none_or(|floor| size < floor) {
                    continue;
                }
                let whole = view.index.is_function(node);
                let features = if whole {
                    Some(st.as_slice().into())
                } else if options.grain == LibraryGrain::Anchor {
                    Some(subtree_nodes(&view, &[node]).into())
                } else {
                    None
                };
                let (sequence, histogram) = features
                    .map_or_else(Default::default, |nodes: Box<[NodeId]>| {
                        anchor_features(f, &nodes)
                    });
                let di = self.enclosing(fi, &view.flat.byte_range(node));
                out.push(RefAnchor {
                    language: f.language().to_owned(),
                    hash: hashes.hash(node),
                    size,
                    sequence,
                    histogram,
                    whole_unit: whole,
                    symbol: di.map_or_default(|di| self.table.defs[di].name.clone()),
                    public: di.is_some_and(|di| self.public[di]),
                    file: shown.clone(),
                    line: view.flat.start_point(node).row + 1,
                });
            }
        }
        out
    }

    /// The top-level definition of file `fi` whose unit spans `range`.
    fn enclosing(&self, fi: usize, range: &Range<usize>) -> Option<usize> {
        self.ranges[fi]
            .iter()
            .find(|(r, _)| r.start <= range.start && range.end <= r.end)
            .map(|&(_, di)| di)
    }
}

/// The near-miss features of the region `nodes` of `f` covers: its hash sequence and its
/// node-type histogram.
fn anchor_features(f: &FileDigest, nodes: &[NodeId]) -> (Vec<u64>, Vec<(String, u32)>) {
    let hashes = f.subtrees();
    let sequence = nodes.iter().map(|&n| hashes.hash(n)).collect();
    let histogram = histogram_of(f.tree(), nodes)
        .into_iter()
        .map(|(t, c)| (t.to_owned(), c))
        .collect();
    (sequence, histogram)
}

/// A library file's path as a label shows it: relative to the root it was found under,
/// `/`-separated, so a depot's version slug never reaches a finding.
pub(crate) fn root_relative(file: &Path, roots: &[PathBuf]) -> String {
    roots
        .iter()
        .find_map(|r| file.strip_prefix(r).ok())
        .map_or_else(
            || file.to_string_lossy().into_owned(),
            |rel| {
                rel.components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            },
        )
}
