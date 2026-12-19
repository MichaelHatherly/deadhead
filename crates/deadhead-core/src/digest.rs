//! A parsed file reduced to what the corpus stages read: the flat tree, the concept index,
//! the source, every active rule's reading and the suppression directives, keyed by a
//! content hash. The native tree-sitter tree is dropped once flattened, so no corpus stage
//! can reach it.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tracing::info_span;

use crate::clones::{SubtreeHashes, kind_hashes};
use crate::cpp_lookup::{CppScopes, cpp_bindings};
use crate::file_query::FileQuery;
use crate::flat_tree::{FlatTree, ParsedFile, StoredTree};
use crate::linkage::{LinkageCaptures, LinkageFlag, linkage, module_bindings};
use crate::patterns::{PatternQuery, index_patterns};
use crate::predicates::PredicateError;
use crate::profile::LanguageProfile;
use crate::query_index::{QueryIndex, QueryIndexError};
use crate::rules::{FileMeasures, Rule, RuleError, measure_file};
use crate::suppress::{Suppressions, suppressions};
use crate::units::FileView;

/// What a digest depends on, and so what a cache keys it by: the file's bytes, its
/// language and the text of its queries, the resolved config, and the scripts its rules
/// run. The path is not part of it; a moved file with the same content digests the same way.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DigestKey {
    pub content: blake3::Hash,
    pub language: Cow<'static, str>,
    /// The dialect of `language` the file parsed as; `queries` covers it.
    pub dialect: Option<Cow<'static, str>>,
    /// [`CompiledLanguage::queries_hash`]: the config names query files by path, so the
    /// text they held is keyed here.
    pub queries: blake3::Hash,
    /// The resolved config's [`Config::fingerprint`](crate::Config::fingerprint).
    pub config: u64,
    /// The content hash of each scripted rule's script, in rule order.
    pub scripts: Vec<blake3::Hash>,
}

/// The key a digest of bytes hashing to `content` carries under `language`, `rules` and the
/// config fingerprint `config`.
// deadhead-ignore: low_cohesion -- FileDigest's accessors each read one field and none another
pub(crate) fn digest_key(
    language: &CompiledLanguage,
    rules: &[Arc<dyn Rule>],
    config: u64,
    content: blake3::Hash,
) -> DigestKey {
    DigestKey {
        content,
        language: language.profile().name.clone(),
        dialect: language.profile().dialect.clone(),
        queries: language.queries_hash,
        config,
        scripts: rules.iter().filter_map(|r| r.script_hash()).collect(),
    }
}

/// Why a file cannot be digested.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DigestError {
    /// The grammar's message is part of this one, so it is not also chained as a source.
    #[error("{}: grammar does not load: {error}", path.display())]
    Grammar {
        path: PathBuf,
        error: tree_sitter::LanguageError,
    },
    #[error("{}: tree-sitter returned no tree", path.display())]
    Parse { path: PathBuf },
    /// The rule's message is part of this one, so it is not also chained as a source.
    #[error("{}: {rule}", path.display())]
    Rule { path: PathBuf, rule: RuleError },
    /// A pattern query's predicate could not test a match, a predicate script that raised
    /// say. The predicate's message is part of this one.
    #[error("{}: {predicate}", path.display())]
    Predicate {
        path: PathBuf,
        predicate: PredicateError,
    },
}

/// The last scan's language queries. Pattern rules depend on the current script host.
#[derive(Clone, Default)]
pub struct QueryCache {
    profiles: Vec<Arc<CompiledProfile>>,
    compilations: usize,
}

impl QueryCache {
    pub fn compilations(&self) -> usize {
        self.compilations
    }

    pub(crate) fn lookup(&mut self, profile: &LanguageProfile) -> Option<CompiledLanguage> {
        let found = self.profiles.iter().find(|p| p.profile == *profile);
        if found.is_none() {
            self.compilations += 1;
        }
        found.map(|p| CompiledLanguage::from_profile(Arc::clone(p)))
    }

    pub(crate) fn remember(&mut self, languages: &[CompiledLanguage]) {
        self.profiles = languages.iter().map(|l| Arc::clone(&l.compiled)).collect();
    }
}

#[derive(Debug)]
struct CompiledProfile {
    profile: LanguageProfile,
    queries: FileQuery,
    kind_hashes: Box<[u64]>,
    queries_hash: blake3::Hash,
}

/// The profile and pattern queries shared by every file of a language in one scan.
#[derive(Debug)]
pub struct CompiledLanguage {
    compiled: Arc<CompiledProfile>,
    /// The pattern-rule queries for the language, lowest priority first.
    patterns: Vec<PatternQuery>,
    queries_hash: blake3::Hash,
}

impl CompiledLanguage {
    pub fn new(profile: LanguageProfile) -> Result<Self, QueryIndexError> {
        let queries = FileQuery::new(
            &profile.language,
            &profile.query,
            profile.scopes.as_deref(),
            profile.imports.as_deref(),
        )?;
        Ok(Self::from_profile(Arc::new(CompiledProfile {
            kind_hashes: kind_hashes(&profile.language),
            queries_hash: profile_queries_hash(&profile),
            queries,
            profile,
        })))
    }

    fn from_profile(compiled: Arc<CompiledProfile>) -> Self {
        Self {
            queries_hash: compiled.queries_hash,
            compiled,
            patterns: Vec::new(),
        }
    }

    /// This language with `patterns` run over every file it digests for a scan.
    #[must_use]
    pub fn with_patterns(mut self, patterns: Vec<PatternQuery>) -> Self {
        let mut hasher = blake3::Hasher::new();
        hasher.update(self.compiled.queries_hash.as_bytes());
        for p in &patterns {
            hasher.update(p.text_hash().as_bytes());
        }
        self.queries_hash = hasher.finalize();
        self.patterns = patterns;
        self
    }

    pub fn profile(&self) -> &LanguageProfile {
        &self.compiled.profile
    }

    /// The pattern-rule queries the language runs, lowest priority first.
    pub fn patterns(&self) -> &[PatternQuery] {
        &self.patterns
    }

    /// The hash of every query text the language runs over a file: its concept, scopes and
    /// imports queries, its dialect, and its pattern-rule queries in priority order.
    pub fn queries_hash(&self) -> blake3::Hash {
        self.queries_hash
    }
}

fn profile_queries_hash(profile: &LanguageProfile) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new();
    let parts = [
        Some(&profile.query),
        profile.scopes.as_ref(),
        profile.imports.as_ref(),
        profile.dialect.as_ref(),
    ];
    for part in parts {
        match part {
            Some(text) => {
                hasher.update(&[1]);
                hasher.update(&(text.len() as u64).to_le_bytes());
                hasher.update(text.as_bytes());
            }
            None => {
                hasher.update(&[0]);
            }
        }
    }
    hasher.finalize()
}

/// One file of the corpus, digested: its path, language, content hash, flat tree, concept
/// index, source text, what its imports query declares, what C++ lookup reads of it, every
/// named node's structural hash, the active rules' readings of it and its suppression
/// directives. A digest is a shared handle, so a clone is cheap and a warm caller can hold
/// one across scans.
#[derive(Clone, Debug)]
pub struct FileDigest(Arc<Digest>);

#[derive(Debug)]
struct Digest {
    path: PathBuf,
    key: DigestKey,
    tree: FlatTree,
    index: QueryIndex,
    source: Arc<str>,
    linkage: LinkageCaptures,
    cpp: CppScopes,
    subtrees: SubtreeHashes,
    measures: FileMeasures,
    suppressions: Suppressions,
}

impl FileDigest {
    /// The path as the scan collected it, which is the path its findings report.
    pub fn path(&self) -> &Path {
        &self.0.path
    }

    pub fn language(&self) -> &str {
        &self.0.key.language
    }

    pub fn dialect(&self) -> Option<&str> {
        self.0.key.dialect.as_deref()
    }

    pub fn hash(&self) -> blake3::Hash {
        self.0.key.content
    }

    pub fn key(&self) -> &DigestKey {
        &self.0.key
    }

    pub fn tree(&self) -> &FlatTree {
        &self.0.tree
    }

    pub fn index(&self) -> &QueryIndex {
        &self.0.index
    }

    pub fn source(&self) -> &str {
        &self.0.source
    }

    /// Whether the file's language ships a scopes query, read as the root scope it always
    /// captures. A file without one binds nothing and resolves nothing across files.
    pub fn has_scopes(&self) -> bool {
        !self.0.index.scope_captures().scopes().is_empty()
    }

    /// What the file's imports query declares: namespace regions, exports, imports,
    /// splice targets and registered definitions. Empty for a language with none.
    pub fn linkage(&self) -> &LinkageCaptures {
        &self.0.linkage
    }

    /// What C++ lookup reads of the file beyond its namespace regions. Empty for another
    /// language.
    pub(crate) fn cpp_scopes(&self) -> &CppScopes {
        &self.0.cpp
    }

    /// Every named node's structural hash and size, what clone detection compares.
    pub fn subtrees(&self) -> &SubtreeHashes {
        &self.0.subtrees
    }

    pub fn view(&self) -> FileView<'_> {
        FileView::new(&self.0.tree, &self.0.index, &self.0.source)
    }

    /// Each active rule's reading, indexed as the rule set the digest was taken with.
    pub fn measures(&self) -> &FileMeasures {
        &self.0.measures
    }

    /// The file's `deadhead-ignore` directives, and a warning per metric name in them that
    /// no active rule or corpus pass reports.
    pub fn suppressions(&self) -> &Suppressions {
        &self.0.suppressions
    }
}

/// What a scan measures each file with: its `rules`, the scripted corpus pass names
/// `passes` its config declares, which a directive may name, and `config`, the fingerprint
/// of the config it resolved. The default measures nothing.
#[derive(Clone, Copy, Default)]
pub struct ScanRules<'a> {
    pub rules: &'a [Arc<dyn Rule>],
    pub passes: &'a [String],
    pub config: u64,
}

impl<'a> ScanRules<'a> {
    /// A scan measuring `rules`, with no scripted pass and a config fingerprint of 0.
    pub fn measuring(rules: &'a [Arc<dyn Rule>]) -> Self {
        Self {
            rules,
            ..Self::default()
        }
    }
}

/// Parses `bytes` as `language`, flattens the tree, indexes it, measures every rule of
/// `scan` over it and reads its directives, which may name a rule or one of the scan's
/// scripted corpus passes. `path` is stored as given and names the file in directive
/// warnings. The native tree is dropped before this returns.
///
/// Source need not be UTF-8: a byte sequence that is not valid UTF-8 reads as U+FFFD before
/// parsing, so byte offsets and line numbers stay consistent with the stored text and a
/// file in a legacy encoding is still analysed. The content hash covers the bytes as read.
pub fn digest_file(
    language: &CompiledLanguage,
    scan: ScanRules<'_>,
    path: &Path,
    bytes: &[u8],
) -> Result<FileDigest, DigestError> {
    digest(language, path, bytes, Reading::Scan(scan))
}

/// A library file digested for comparison only: parsed, indexed and hashed as
/// [`digest_file`] does, but with no rule measured, no directive read and no reference
/// resolved, since a file that is never scored needs none of them. Its definitions and
/// declared linkage are kept, which is what its publicness is read from.
pub fn digest_reference(
    language: &CompiledLanguage,
    path: &Path,
    bytes: &[u8],
) -> Result<FileDigest, DigestError> {
    digest(language, path, bytes, Reading::Reference)
}

/// Whether a digest is of a scanned file or of a library's, which measures nothing.
#[derive(Clone, Copy)]
enum Reading<'a> {
    Scan(ScanRules<'a>),
    Reference,
}

impl<'a> Reading<'a> {
    fn rules(self) -> &'a [Arc<dyn Rule>] {
        match self {
            Self::Scan(scan) => scan.rules,
            Self::Reference => &[],
        }
    }

    fn config(self) -> u64 {
        match self {
            Self::Scan(scan) => scan.config,
            Self::Reference => 0,
        }
    }

    /// The directives in `view`, the file at `path`; a library file reads none.
    fn suppressions(self, view: &FileView<'_>, path: &Path) -> Suppressions {
        match self {
            Self::Scan(scan) => {
                suppressions(view, &path.to_string_lossy(), scan.rules, scan.passes)
            }
            Self::Reference => Suppressions::default(),
        }
    }
}

fn digest(
    language: &CompiledLanguage,
    path: &Path,
    bytes: &[u8],
    reading: Reading<'_>,
) -> Result<FileDigest, DigestError> {
    let rules = reading.rules();
    let source = String::from_utf8_lossy(bytes);
    let native =
        info_span!("parse").in_scope(|| parse(&language.profile().language, &source, path))?;
    let tree = info_span!("flatten").in_scope(|| FlatTree::from_tree(&native));
    let parsed = ParsedFile {
        tree: &native,
        flat: &tree,
        source: &source,
    };
    let read = info_span!("queries").in_scope(|| language.compiled.queries.run(parsed));
    let cpp =
        if linkage(&language.profile().name).is_some_and(|l| l.has(LinkageFlag::NamespaceLookup)) {
            CppScopes::read(&tree, &source, read.linkage.regions())
        } else {
            CppScopes::default()
        };
    let scan = matches!(reading, Reading::Scan(_));
    let mut index = QueryIndex::from_captures(parsed, read.concepts, read.scopes, scan);
    if scan {
        bind_qualified_members(language, parsed, &read.linkage, &cpp, &mut index);
    }
    if scan && !language.patterns.is_empty() {
        add_patterns(language, parsed, &mut index, path)?;
    }
    info_span!("drop_tree").in_scope(|| drop(native));
    let subtrees = info_span!("subtrees")
        .in_scope(|| SubtreeHashes::compute(&tree, &index, &language.compiled.kind_hashes));
    let view = FileView::new(&tree, &index, &source);
    let measures = info_span!("measure")
        .in_scope(|| measure_file(&view, rules))
        .map_err(|rule| DigestError::Rule {
            path: path.to_owned(),
            rule,
        })?;
    let suppressions = info_span!("suppressions").in_scope(|| reading.suppressions(&view, path));
    Ok(FileDigest(Arc::new(Digest {
        path: path.to_owned(),
        key: digest_key(language, rules, reading.config(), blake3::hash(bytes)),
        source: Arc::from(source),
        tree,
        index,
        linkage: read.linkage,
        cpp,
        subtrees,
        measures,
        suppressions,
    })))
}

/// Adds to `index` the in-file bindings of the qualified references `parsed` holds into its
/// own modules, where `language` qualifies namespaces, or those C++ lookup makes;
/// `captures` gives the module regions and `cpp` what C++ lookup reads beyond them.
fn bind_qualified_members(
    language: &CompiledLanguage,
    parsed: ParsedFile<'_>,
    captures: &LinkageCaptures,
    cpp: &CppScopes,
    index: &mut QueryIndex,
) {
    let Some(link) = linkage(&language.profile().name) else {
        return;
    };
    let view = FileView::new(parsed.flat, index, parsed.source);
    match (link.access.as_ref(), link.has(LinkageFlag::NamespaceLookup)) {
        (Some(access), _) => index.add_bindings(module_bindings(&view, captures.regions(), access)),
        (None, true) => index.decide(cpp_bindings(&view, captures.regions(), cpp)),
        (None, false) => {}
    }
}

/// Files what `language`'s pattern queries capture in `parsed` into `index`; `path` names
/// the file in a failing predicate's error.
fn add_patterns(
    language: &CompiledLanguage,
    parsed: ParsedFile<'_>,
    index: &mut QueryIndex,
    path: &Path,
) -> Result<(), DigestError> {
    let _span = info_span!("patterns").entered();
    let patterns =
        index_patterns(parsed, Some(index), &language.patterns).map_err(|predicate| {
            DigestError::Predicate {
                path: path.to_owned(),
                predicate,
            }
        })?;
    index.set_patterns(patterns);
    Ok(())
}

/// The native tree of `source` in `grammar`; `path` names the file in the error.
fn parse(
    grammar: &tree_sitter::Language,
    source: &str,
    path: &Path,
) -> Result<tree_sitter::Tree, DigestError> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(grammar)
        .map_err(|error| DigestError::Grammar {
            path: path.to_owned(),
            error,
        })?;
    parser
        .parse(source.as_bytes(), None)
        .ok_or_else(|| DigestError::Parse {
            path: path.to_owned(),
        })
}

/// Why stored bytes do not read back as a digest: they do not decode, or what they decode to
/// does not fit the source they are read against.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DigestDecodeError {
    #[error("stored digest does not decode: {0}")]
    Decode(String),
    #[error("stored digest does not fit its source")]
    Mismatch,
}

/// What a digest stores of itself: everything parsing, querying and measuring produced that
/// cannot be rebuilt cheaply from the source. The subtree hashes, the concept bitsets and the
/// tree's links and points can, so they are not written.
#[derive(Serialize)]
struct StoredRef<'a> {
    tree: StoredTree,
    index: &'a QueryIndex,
    linkage: &'a LinkageCaptures,
    cpp: &'a CppScopes,
    measures: &'a FileMeasures,
    suppressions: &'a Suppressions,
}

/// [`StoredRef`] read back, field for field.
#[derive(Deserialize)]
struct Stored {
    tree: StoredTree,
    index: QueryIndex,
    linkage: LinkageCaptures,
    cpp: CppScopes,
    measures: FileMeasures,
    suppressions: Suppressions,
}

fn bincode_config() -> impl bincode::config::Config {
    bincode::config::standard()
}

/// `digest` as bytes [`decode_digest`] reads back, for a cache that keeps digests between
/// runs. The source is not included: the reader has it, having hashed it to find the entry.
pub fn encode_digest(digest: &FileDigest) -> Vec<u8> {
    let d = &digest.0;
    let stored = StoredRef {
        tree: d.tree.to_stored(),
        index: &d.index,
        linkage: &d.linkage,
        cpp: &d.cpp,
        measures: &d.measures,
        suppressions: &d.suppressions,
    };
    bincode::serde::encode_to_vec(&stored, bincode_config())
        .expect("a digest serialises: every map key is a plain value")
}

/// The file a stored digest is read back as: its `path`, which the digest's directive
/// warnings name wherever the original was collected, the `source` bytes the digest was
/// taken from, the `language` that parses them, and the `key` the digest carries.
pub struct StoredSource<'a> {
    pub path: &'a Path,
    pub source: &'a [u8],
    pub language: &'a CompiledLanguage,
    pub key: DigestKey,
}

/// The digest [`encode_digest`] wrote, read back as the given [`StoredSource`].
pub fn decode_digest(
    bytes: &[u8],
    StoredSource {
        path,
        source,
        language,
        key,
    }: StoredSource<'_>,
) -> Result<FileDigest, DigestDecodeError> {
    let (stored, read): (Stored, usize) =
        bincode::serde::decode_from_slice(bytes, bincode_config())
            .map_err(|e| DigestDecodeError::Decode(e.to_string()))?;
    if read != bytes.len() {
        return Err(DigestDecodeError::Mismatch);
    }
    let Stored {
        tree,
        mut index,
        linkage,
        cpp,
        measures,
        mut suppressions,
    } = stored;
    let text = String::from_utf8_lossy(source);
    let tree = FlatTree::from_stored(language.profile().language.clone(), &tree, text.as_bytes())
        .ok_or(DigestDecodeError::Mismatch)?;
    if !index.restore(tree.node_count()) {
        return Err(DigestDecodeError::Mismatch);
    }
    let file = path.to_string_lossy();
    for warning in &mut suppressions.warnings {
        warning.file = file.clone().into_owned();
    }
    let subtrees = SubtreeHashes::compute(&tree, &index, &language.compiled.kind_hashes);
    Ok(FileDigest(Arc::new(Digest {
        path: path.to_owned(),
        key,
        source: Arc::from(text),
        tree,
        index,
        linkage,
        cpp,
        subtrees,
        measures,
        suppressions,
    })))
}
