//! Naturalness scoring. A function whose token sequence is structurally surprising under the
//! rest of the corpus reads as unidiomatic, and surprise correlates with bugs and smells. A
//! trigram model trained on the scanned corpus gives each function a cross-entropy in bits per
//! token. The model compares structure and never resolves a symbol, so it stays inside the
//! syntactic bargain; like duplicate detection it crosses the file boundary, within one
//! language.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::{DigestKey, FileDigest};
use crate::metrics::severity;
use crate::query_index::Unit;
use crate::report::{Finding, FindingKind, Location};
use crate::rules::relational;
use crate::scoring::{by_value, fires, hundredths, reading as as_value};
use crate::suppress::is_suppressed;
use crate::units::FileView;

/// Add-one smoothing. With a trigram context, three tokens catch local idiom without
/// splitting the counts so fine that every function looks novel.
pub const LAPLACE_ALPHA: f64 = 1.0;

/// A language's model needs this many tokens before its scores mean anything; under it the
/// counts are too sparse and every function scores as surprising.
pub const MIN_CORPUS_TOKENS: usize = 1000;

/// A function needs this many tokens before its own score means anything. Its score is a
/// mean, so a one-liner's rides on a few trigrams; a shorter function still trains the model
/// and is only left unscored and unranked.
pub const MIN_UNIT_TOKENS: usize = 30;

/// Weight on the corpus model against the per-file cache, `P = λ·P_global + (1-λ)·P_cache`
/// (Tu et al., "On the Localness of Software"): a function stands out only when it breaks its
/// own file's idiom, not merely the corpus's. Hellendoorn & Devanbu found 0.5 best for code.
pub const CACHE_LAMBDA: f64 = 0.5;

/// The token id of the start sentinel padding every sequence, so the first real token is
/// predicted from context like any other. No real token interns to it.
const SEQ_START: u32 = 0;

/// The pre-order leaf tokens of `unit`, stopping at nested callables so each is scored on its
/// own. A named leaf (identifier, literal) reduces to its node type, dropping the name or
/// value; an anonymous leaf (operator, keyword, punctuation) keeps its trimmed text, so
/// distinct idioms stay distinct where the grammar spells them as separate tokens.
// deadhead-ignore: low_cohesion -- the trigram pass's token, model and cache types, each self-contained
pub fn token_stream<'a>(view: &FileView<'a>, unit: &Unit) -> Vec<&'a str> {
    let mut out = Vec::new();
    for &root in unit.nodes() {
        for n in view.own_nodes(root) {
            if view.flat.first_child(n).is_some() {
                continue;
            }
            out.push(if view.flat.is_named(n) {
                view.flat.kind_name(n)
            } else {
                view.trimmed(n)
            });
        }
    }
    out
}

/// Token strings interned to dense ids, id 0 held by the start sentinel.
#[derive(Debug)]
pub struct TokenTable<'a> {
    ids: HashMap<&'a str, u32>,
}

impl Default for TokenTable<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> TokenTable<'a> {
    pub fn new() -> Self {
        Self {
            ids: HashMap::new(),
        }
    }

    /// `token`'s id, assigned on first sight.
    ///
    /// # Panics
    /// Past `u32::MAX` distinct tokens, far beyond any grammar's vocabulary.
    pub fn intern(&mut self, token: &'a str) -> u32 {
        let next = u32::try_from(self.ids.len() + 1).expect("token ids fit u32");
        *self.ids.entry(token).or_insert(next)
    }
}

/// Trigram counts over a corpus: each `(w1, w2, w3)` and its `(w1, w2)` context, plus the
/// vocabulary size the smoothing spreads probability across. Keys are the ids packed into one
/// integer, see [`trigram_key`] and [`context_key`].
#[derive(Clone, Debug, Default)]
pub struct NGramModel {
    trigrams: FxHashMap<u128, u32>,
    contexts: FxHashMap<u64, u32>,
    /// How often each token id occurs, so a token leaves the vocabulary with its last use.
    tokens: Vec<u32>,
    vocabulary: usize,
}

impl NGramModel {
    /// A trigram model over `streams`, each padded with two start sentinels. The sentinel
    /// is context only, never part of the vocabulary.
    pub fn new<'s>(streams: impl IntoIterator<Item = &'s [u32]>) -> Self {
        let mut model = Self::default();
        for tokens in streams {
            model.add(tokens);
        }
        model
    }

    /// Trains the model on one more stream.
    fn add(&mut self, tokens: &[u32]) {
        for &t in tokens {
            self.count_token(t as usize, 1);
        }
        for key in trigrams(tokens) {
            *self.trigrams.entry(trigram_key(key)).or_insert(0) += 1;
            *self.contexts.entry(context_key(key)).or_insert(0) += 1;
        }
    }

    fn count_token(&mut self, t: usize, n: u32) {
        if t >= self.tokens.len() {
            self.tokens.resize(t + 1, 0);
        }
        if self.tokens[t] == 0 {
            self.vocabulary += 1;
        }
        self.tokens[t] += n;
    }

    /// Trains the model on `streams`, counting chunks of them in parallel and summing the
    /// counts, which leaves the model [`Self::add`] on each in turn would.
    fn train<S: AsRef<[u32]> + Sync>(&mut self, streams: &[S]) {
        let counted = streams
            .par_iter()
            .fold(Self::default, |mut model, tokens| {
                model.add(tokens.as_ref());
                model
            })
            .reduce(Self::default, Self::merged);
        self.absorb(counted);
    }

    /// The counts of both models summed, folding the smaller into the larger.
    fn merged(self, other: Self) -> Self {
        let (mut into, from) = if self.trigrams.len() >= other.trigrams.len() {
            (self, other)
        } else {
            (other, self)
        };
        into.absorb(from);
        into
    }

    /// Adds `other`'s counts to this model's.
    fn absorb(&mut self, other: Self) {
        for (t, &n) in other.tokens.iter().enumerate() {
            if n > 0 {
                self.count_token(t, n);
            }
        }
        for (key, n) in other.trigrams {
            *self.trigrams.entry(key).or_insert(0) += n;
        }
        for (key, n) in other.contexts {
            *self.contexts.entry(key).or_insert(0) += n;
        }
    }

    /// Untrains a stream [`Self::add`] trained, leaving the model as if it never had.
    fn remove(&mut self, tokens: &[u32]) {
        for &t in tokens {
            let count = &mut self.tokens[t as usize];
            *count -= 1;
            if *count == 0 {
                self.vocabulary -= 1;
            }
        }
        for key in trigrams(tokens) {
            decrement(&mut self.trigrams, &trigram_key(key));
            decrement(&mut self.contexts, &context_key(key));
        }
    }

    /// How many distinct tokens the model was trained on.
    pub fn vocabulary(&self) -> usize {
        self.vocabulary
    }

    /// The smoothed probability of `key[2]` following `key[0], key[1]`, add-one over the
    /// vocabulary.
    #[allow(
        clippy::cast_precision_loss,
        reason = "counts and vocabularies are far below 2^52"
    )]
    fn smoothed_prob(&self, key: [u32; 3]) -> f64 {
        let seen = self.trigrams.get(&trigram_key(key)).copied().unwrap_or(0);
        let context = self.contexts.get(&context_key(key)).copied().unwrap_or(0);
        (f64::from(seen) + LAPLACE_ALPHA)
            / (f64::from(context) + LAPLACE_ALPHA * self.vocabulary as f64)
    }
}

/// A trigram's three ids packed into one key.
fn trigram_key([a, b, c]: [u32; 3]) -> u128 {
    (u128::from(a) << 64) | (u128::from(b) << 32) | u128::from(c)
}

/// The `(w1, w2)` context of a trigram.
fn context_key([a, b, _]: [u32; 3]) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}

fn decrement<K: std::hash::Hash + Eq>(counts: &mut FxHashMap<K, u32>, key: &K) {
    if let Some(count) = counts.get_mut(key) {
        *count -= 1;
        if *count == 0 {
            counts.remove(key);
        }
    }
}

/// Every trigram of `tokens` padded with two start sentinels, one per token.
fn trigrams(tokens: &[u32]) -> impl Iterator<Item = [u32; 3]> + '_ {
    tokens.iter().enumerate().map(move |(i, &t)| {
        let back = |k: usize| if i >= k { tokens[i - k] } else { SEQ_START };
        [back(2), back(1), t]
    })
}

/// Mean bits per token to encode `tokens` under `λ·P_global + (1-λ)·P_cache`: the smoothed
/// surprise of each token given its two predecessors, averaged. Higher is a more surprising,
/// less idiomatic function; an empty stream scores zero.
#[allow(
    clippy::cast_precision_loss,
    reason = "token counts are far below 2^52"
)]
pub fn interpolated_cross_entropy(
    tokens: &[u32],
    global: &NGramModel,
    cache: &NGramModel,
    lambda: f64,
) -> f64 {
    if tokens.is_empty() {
        return 0.0;
    }
    let mut total = 0.0;
    for key in trigrams(tokens) {
        let p = lambda * global.smoothed_prob(key) + (1.0 - lambda) * cache.smoothed_prob(key);
        total -= p.log2();
    }
    total / tokens.len() as f64
}

/// How `:unnatural` reads a corpus: the absolute `band` in centibits, the percentile `cut`,
/// the corpus token floor under which a language is skipped, and the unit token floor under
/// which a function trains the model but is not scored.
#[derive(Clone, Copy, Debug)]
pub struct UnnaturalReading {
    pub band: (usize, usize),
    pub cut: f64,
    pub min_tokens: usize,
    pub min_unit_tokens: usize,
}

impl UnnaturalReading {
    /// `band` and `cut` at the default token floors.
    pub fn new(band: (usize, usize), cut: f64) -> Self {
        Self {
            band,
            cut,
            min_tokens: MIN_CORPUS_TOKENS,
            min_unit_tokens: MIN_UNIT_TOKENS,
        }
    }
}

/// The `:unnatural` pass, on by default.
pub struct Unnatural;

impl CorpusPass for Unnatural {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        let reading = UnnaturalReading::new(cx.config.relational().unnatural, cx.config.cut());
        cluster_unnatural_with(cx.files, &reading, cx.naturalness())
    }
}

/// One file's functions interned, in unit order, and the digest key they were read under.
#[derive(Debug)]
struct FileTokens {
    key: DigestKey,
    units: Vec<Vec<u32>>,
}

/// One language's model over a set of files, each file's interned tokens, and the table that
/// interned them. Token ids are never reused, so a kept file's tokens stay valid however the
/// rest of the corpus moves.
#[derive(Debug, Default)]
struct LanguageModel {
    table: FxHashMap<String, u32>,
    files: HashMap<PathBuf, FileTokens>,
    global: NGramModel,
}

impl LanguageModel {
    /// Moves the model to the files `members` of `files`: untrains each file it holds that is
    /// gone or read under another key, and tokenises and trains each it does not hold. Returns
    /// how many files it tokenised.
    fn update(&mut self, files: &[FileDigest], members: &[usize]) -> usize {
        let current: HashMap<&std::path::Path, &DigestKey> = members
            .iter()
            .map(|&fi| (files[fi].path(), files[fi].key()))
            .collect();
        let stale: Vec<PathBuf> = self
            .files
            .iter()
            .filter(|(path, held)| current.get(path.as_path()) != Some(&&held.key))
            .map(|(path, _)| path.clone())
            .collect();
        for path in stale {
            if let Some(held) = self.files.remove(&path) {
                for tokens in &held.units {
                    self.global.remove(tokens);
                }
            }
        }
        let missing: Vec<usize> = members
            .iter()
            .copied()
            .filter(|&fi| !self.files.contains_key(files[fi].path()))
            .collect();
        let local: Vec<LocalTokens<'_>> = missing
            .par_iter()
            .map(|&fi| {
                let view = files[fi].view();
                let units: Vec<Vec<&str>> = view
                    .units()
                    .iter()
                    .map(|u| token_stream(&view, u))
                    .collect();
                LocalTokens::new(&units)
            })
            .collect();
        let interned = self.intern_files(local);
        let streams: Vec<&[u32]> = interned.iter().flatten().map(Vec::as_slice).collect();
        self.global.train(&streams);
        for (&fi, units) in missing.iter().zip(interned) {
            let f = &files[fi];
            let key = f.key().clone();
            self.files
                .insert(f.path().to_owned(), FileTokens { key, units });
        }
        missing.len()
    }

    fn intern(&mut self, token: &str) -> u32 {
        if let Some(&id) = self.table.get(token) {
            return id;
        }
        let id = u32::try_from(self.table.len() + 1).expect("token ids fit u32");
        self.table.insert(token.to_owned(), id);
        id
    }

    /// Each file's units in the model's ids. Folding the files' own tables into the model's in
    /// corpus order gives every token the id interning the corpus token by token would.
    fn intern_files(&mut self, files: Vec<LocalTokens<'_>>) -> Vec<Vec<Vec<u32>>> {
        let ids: Vec<Vec<u32>> = files
            .iter()
            .map(|f| f.words.iter().map(|w| self.intern(w)).collect())
            .collect();
        files
            .into_par_iter()
            .zip(ids)
            .map(|(f, ids)| {
                let mut units = f.units;
                for t in units.iter_mut().flatten() {
                    *t = ids[*t as usize];
                }
                units
            })
            .collect()
    }
}

/// One file's units interned against a table of the file's own: `words[i]` is the token with
/// local id `i`, ids assigned in order of first sight.
#[derive(Debug)]
struct LocalTokens<'a> {
    words: Vec<&'a str>,
    units: Vec<Vec<u32>>,
}

impl<'a> LocalTokens<'a> {
    fn new(units: &[Vec<&'a str>]) -> Self {
        let mut ids: FxHashMap<&'a str, u32> = FxHashMap::default();
        let mut words = Vec::new();
        let units = units
            .iter()
            .map(|unit| {
                unit.iter()
                    .map(|&t| {
                        *ids.entry(t).or_insert_with(|| {
                            words.push(t);
                            u32::try_from(words.len() - 1).expect("token ids fit u32")
                        })
                    })
                    .collect()
            })
            .collect();
        Self { words, units }
    }
}

/// The naturalness models a scan trained, kept so the next scan of an edited corpus
/// tokenises and retrains only the files that changed. A score reads the model's counts and
/// vocabulary alone, which a model moved file by file holds the same as one trained afresh.
#[derive(Debug, Default)]
pub struct NaturalnessCache {
    models: Mutex<HashMap<String, LanguageModel>>,
    tokenised: AtomicUsize,
}

impl NaturalnessCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many files the cache's scans have tokenised, over its life.
    pub fn tokenised(&self) -> usize {
        self.tokenised.load(Ordering::Relaxed)
    }
}

/// One function carried through scoring: its file, interned tokens, where it is, and whether
/// an author accepted the finding.
struct NaturalnessUnit<'m> {
    file: usize,
    tokens: &'m [u32],
    location: Location,
    suppressed: bool,
}

/// Functions whose token sequence is surprising under their language's corpus model,
/// reported as `:unnatural` with both scores: the absolute cross-entropy band in centibits,
/// and the percentile among the language's scored functions. Each function is read against
/// the corpus model interpolated with its own file's cache model, both trained on every
/// function including itself. A language under `min_tokens` tokens is skipped. Findings come
/// back by descending value, then file and line.
pub fn cluster_unnatural(files: &[FileDigest], reading: &UnnaturalReading) -> Vec<Finding> {
    cluster_unnatural_with(files, reading, None)
}

/// [`cluster_unnatural`], moving the models `cache` holds from the last scan's files to these
/// rather than training them afresh, which changes no result.
pub fn cluster_unnatural_with(
    files: &[FileDigest],
    reading: &UnnaturalReading,
    cache: Option<&NaturalnessCache>,
) -> Vec<Finding> {
    let sites: Vec<Vec<(Location, bool)>> = files.par_iter().map(file_sites).collect();
    let mut by_language: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (fi, f) in files.iter().enumerate() {
        by_language.entry(f.language()).or_default().push(fi);
    }
    let mut fresh = HashMap::new();
    let mut held = cache.map(|c| c.models.lock().unwrap_or_else(PoisonError::into_inner));
    let models = held.as_deref_mut().unwrap_or(&mut fresh);
    let mut findings = Vec::new();
    for (language, members) in &by_language {
        let model = models.entry((*language).to_owned()).or_default();
        let tokenised = model.update(files, members);
        if let Some(cache) = cache {
            cache.tokenised.fetch_add(tokenised, Ordering::Relaxed);
        }
        let model = &*model;
        let mut units = Vec::new();
        for &fi in members {
            let tokens = &model.files[files[fi].path()].units;
            for (tokens, (location, suppressed)) in tokens.iter().zip(&sites[fi]) {
                units.push(NaturalnessUnit {
                    file: fi,
                    tokens,
                    location: location.clone(),
                    suppressed: *suppressed,
                });
            }
        }
        let total: usize = units.iter().map(|u| u.tokens.len()).sum();
        if total < reading.min_tokens {
            continue;
        }
        findings.extend(unnatural_in_language(&units, &model.global, reading));
    }
    by_value(findings)
}

/// One file's functions, each with its location and whether a directive accepts it.
fn file_sites(f: &FileDigest) -> Vec<(Location, bool)> {
    let view = f.view();
    let path = f.path().to_string_lossy();
    let directives = &f.suppressions().directives;
    view.units()
        .iter()
        .map(|u| {
            let line = u.firstline();
            (
                Location::new(path.as_ref(), line, view.unit_name(u)),
                is_suppressed(directives, line, relational::UNNATURAL),
            )
        })
        .collect()
}

/// The findings of one language's units, each scored against the language model `global`
/// and its file's cache. Ranked on the cross-entropy itself rather than the centibit value
/// the band reads, so functions the model separates never tie.
fn unnatural_in_language(
    units: &[NaturalnessUnit<'_>],
    global: &NGramModel,
    reading: &UnnaturalReading,
) -> Vec<Finding> {
    // Units arrive grouped by file in corpus order, so each file's run is contiguous.
    let runs: Vec<&[NaturalnessUnit<'_>]> = units.chunk_by(|a, b| a.file == b.file).collect();
    let scored: Vec<(&NaturalnessUnit<'_>, f64)> = runs
        .par_iter()
        .flat_map_iter(|run| {
            let scored: Vec<&NaturalnessUnit<'_>> = run
                .iter()
                .filter(|u| u.tokens.len() >= reading.min_unit_tokens)
                .collect();
            let cache = if scored.is_empty() {
                NGramModel::default()
            } else {
                NGramModel::new(run.iter().map(|u| u.tokens))
            };
            scored
                .into_iter()
                .map(|u| {
                    let h = interpolated_cross_entropy(u.tokens, global, &cache, CACHE_LAMBDA);
                    (u, h)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mut sorted: Vec<f64> = scored.iter().map(|&(_, h)| h).collect();
    sorted.sort_by(f64::total_cmp);
    scored
        .into_iter()
        .filter_map(|(u, h)| {
            let value = hundredths(h);
            let absolute = severity(value, reading.band);
            #[allow(clippy::cast_precision_loss, reason = "unit counts are far below 2^52")]
            let pct = sorted.partition_point(|&s| s <= h) as f64 / sorted.len() as f64;
            fires(absolute, Some(pct), reading.cut).then(|| Finding {
                metric: relational::UNNATURAL.to_owned(),
                kind: FindingKind::Scalar,
                value: Some(as_value(value)),
                absolute,
                percentile: Some(pct),
                suppressed: u.suppressed,
                locations: vec![u.location.clone()],
                distance: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic streams over a small vocabulary, long and short, some empty, so trigrams
    /// and contexts repeat across streams and chunks.
    fn streams(n: usize) -> Vec<Vec<u32>> {
        let mut state = 0x2545_f491_u64;
        let mut next = move |m: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u32::try_from((state >> 33) % m).unwrap()
        };
        (0..n)
            .map(|_| {
                let len = next(60);
                (0..len).map(|_| 1 + next(40)).collect()
            })
            .collect()
    }

    fn assert_same(a: &NGramModel, b: &NGramModel) {
        assert_eq!(a.trigrams, b.trigrams);
        assert_eq!(a.contexts, b.contexts);
        assert_eq!(a.vocabulary, b.vocabulary);
        let used = |m: &NGramModel| {
            let mut t = m.tokens.clone();
            while t.last() == Some(&0) {
                t.pop();
            }
            t
        };
        assert_eq!(used(a), used(b));
    }

    // Training in parallel chunks merges integer counts, so the model, and every score read
    // from it, is the one serial training builds, onto an empty model or one already trained.
    #[test]
    fn parallel_training_counts_as_serial_training() {
        let all = streams(2000);
        let serial = NGramModel::new(all.iter().map(Vec::as_slice));
        let mut parallel = NGramModel::default();
        parallel.train(&all);
        assert_same(&parallel, &serial);

        let (kept, fresh) = all.split_at(700);
        let mut topped = NGramModel::new(kept.iter().map(Vec::as_slice));
        topped.train(fresh);
        assert_same(&topped, &serial);

        let cache = NGramModel::new(all[..50].iter().map(Vec::as_slice));
        for s in &all {
            let a = interpolated_cross_entropy(s, &parallel, &cache, CACHE_LAMBDA);
            let b = interpolated_cross_entropy(s, &serial, &cache, CACHE_LAMBDA);
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    // Interning each file on its own and then folding the files' tables in corpus order gives
    // every token the id one serial pass over the corpus gives it.
    #[test]
    fn interning_files_in_parallel_assigns_first_seen_ids() {
        let words = ["fn", "(", ")", "identifier", "{", "}", "let", "=", ";", "+"];
        let files: Vec<Vec<Vec<&str>>> = streams(300)
            .chunks(7)
            .map(|units| {
                units
                    .iter()
                    .map(|u| u.iter().map(|&t| words[t as usize % words.len()]).collect())
                    .collect()
            })
            .collect();
        let mut serial = LanguageModel::default();
        serial.intern("let");
        let expected: Vec<Vec<Vec<u32>>> = files
            .iter()
            // deadhead-ignore: duplicate -- interns nested token streams, as its twin does through a different table
            .map(|units| {
                units
                    .iter()
                    .map(|u| u.iter().map(|t| serial.intern(t)).collect())
                    .collect()
            })
            .collect();
        let mut model = LanguageModel::default();
        model.intern("let");
        let local: Vec<LocalTokens<'_>> = files.iter().map(|f| LocalTokens::new(f)).collect();
        assert_eq!(model.intern_files(local), expected);
        assert_eq!(model.table, serial.table);
    }
}
