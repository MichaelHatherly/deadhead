//! Near-miss clone detection: functions close in shape but not identical. A prefix-filter
//! index over subtree-hash multisets (AllPairs) proposes candidate pairs, a banded
//! characteristic-vector radius over node-type histograms (DECKARD) filters them, and the
//! order-aware LCS similarity of their pre-order subtree-hash sequences (NiCad) decides
//! them. The index and the radius only propose; the LCS is the verdict.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::Ordering;

use rayon::prelude::*;
use tracing::info_span;

use super::pair_cache::{PairCache, PairStores, UnitKey, near_miss_edges};
use super::prefix_filter::{CrossIndex, PrefixIndex};
use super::{fold, name_hash, unit_floor, unit_subtrees};
use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::flat_tree::{FlatTree, NodeId};
use crate::metrics::has_control;
use crate::query_index::Unit;
use crate::report::{Band, Finding, FindingKind, Location};
use crate::rules::relational;
use crate::suppress::{accept_every, is_suppressed};
use crate::union_find;
use crate::units::FileView;

/// The default similarity cutoff for a near-miss, the LCS fraction `|LCS| / max(|a|, |b|)`
/// two functions must reach. A review gate must stay quiet on incidental overlap, so the
/// bar is high.
pub const DEFAULT_THRESHOLD: f64 = 0.85;

/// The default scale of the candidate filter's radius to a function's size band. The radius
/// is a count of node-histogram differences (L1), which grows with function size, so a fixed
/// radius would relate small and large functions. This factor times the band's upper size
/// bound keeps the prefilter generous; the LCS similarity then confirms.
pub const DEFAULT_RADIUS_FACTOR: f64 = 0.5;

/// The cap on the sequence length an LCS compares, bounding its `O(n*m)` cost. Beyond it a
/// comparison reads only the first `LCS_CAP` hashes, so a clone among very large functions
/// is judged on that prefix.
pub const LCS_CAP: usize = 400;

/// How much of a sequence the LCS reads. Every bound on `|LCS|` and every denominator a
/// similarity divides by is measured over this one length.
pub(crate) fn capped_length(sequence: &[u64]) -> usize {
    sequence.len().min(LCS_CAP)
}

/// The length of the longest common subsequence of two hash sequences, over a single
/// rolling row, reading at most [`LCS_CAP`] elements of each.
pub fn lcs_length(a: &[u64], b: &[u64]) -> usize {
    let a = &a[..capped_length(a)];
    let b = &b[..capped_length(b)];
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let mut prev = vec![0usize; b.len() + 1];
    let mut curr = vec![0usize; b.len() + 1];
    for &x in a {
        for (j, &y) in b.iter().enumerate() {
            curr[j + 1] = if x == y {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

fn unit_key(u: &CloneUnit<'_>) -> UnitKey {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&u.digest.to_le_bytes());
    hasher.update(&(u.sequence.len() as u64).to_le_bytes());
    for h in &u.sequence {
        hasher.update(&h.to_le_bytes());
    }
    for &(t, c) in &u.histogram {
        hasher.update(&(t.len() as u64).to_le_bytes());
        hasher.update(t.as_bytes());
        hasher.update(&c.to_le_bytes());
    }
    let mut head = [0; 16];
    head.copy_from_slice(&hasher.finalize().as_bytes()[..16]);
    u128::from_le_bytes(head)
}

/// NiCad's order-aware similarity of two subtree-hash sequences, `|LCS| / max(|a|, |b|)` in
/// `[0, 1]`, lengths capped at [`LCS_CAP`]. The `max` is asymmetric on purpose: a short
/// fragment matching inside a long one scores low, and a reordered match scores below its
/// multiset overlap. Empty inputs score `0.0`.
pub fn clone_similarity(a: &[u64], b: &[u64]) -> f64 {
    let denom = capped_length(a).max(capped_length(b));
    if denom == 0 {
        return 0.0;
    }
    ratio(lcs_length(a, b), denom)
}

#[allow(clippy::cast_precision_loss)] // both counts are at most LCS_CAP
pub(crate) fn ratio(num: usize, denom: usize) -> f64 {
    num as f64 / denom as f64
}

/// A sequence's first [`LCS_CAP`] hashes, sorted: the form [`multiset_overlap`] merges. The
/// prefix covers every element [`lcs_length`] reads, which is what keeps the overlap an
/// upper bound on the LCS; sorting first and truncating after would not.
pub fn sorted_prefix(sequence: &[u64]) -> Vec<u64> {
    let mut out = sequence[..capped_length(sequence)].to_vec();
    out.sort_unstable();
    out
}

/// How many hashes two sorted prefixes share, counting repeats: an upper bound on their LCS,
/// since a common subsequence is a sub-multiset of both sides. Order-blind where the LCS is
/// not, so it only ever skips a pair, never decides one, and it costs a linear merge where
/// the LCS is quadratic.
pub fn multiset_overlap(a: &[u64], b: &[u64]) -> usize {
    let (mut i, mut j, mut shared) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
                shared += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    shared
}

/// A unit's node-type counts, the DECKARD characteristic vector, sorted by type name.
pub type Histogram<'a> = Vec<(&'a str, u32)>;

/// The node-type counts of `nodes`, the DECKARD characteristic vector, sorted by type.
pub fn histogram_of<'a>(tree: &'a FlatTree, nodes: &[NodeId]) -> Histogram<'a> {
    let mut counts: BTreeMap<&'a str, u32> = BTreeMap::new();
    for &n in nodes {
        *counts.entry(tree.kind_name(n)).or_default() += 1;
    }
    counts.into_iter().collect()
}

/// One unit carried through near-miss detection: where it is, whether an author accepted it,
/// its pre-order subtree-hash `sequence` (the LCS verdict reads it), that sequence's
/// [`sorted_prefix`] (the multiset bound reads it), its node-type `histogram` (the candidate
/// query reads it), its exact `digest` (so an exact clone is left to `:duplicate`), and its
/// `size` in named nodes.
#[derive(Clone, Debug)]
pub struct CloneUnit<'a> {
    pub language: &'a str,
    pub location: Location,
    pub suppressed: bool,
    pub sequence: Vec<u64>,
    pub sorted: Vec<u64>,
    pub histogram: Histogram<'a>,
    pub digest: u64,
    pub size: usize,
}

/// The size floor for a unit to compare, or `None` if it never compares: a run clears the
/// function floor when any of its nodes carries control flow, and twice it otherwise. A
/// callable is held to [`unit_floor`], so a control-free one clears twice the floor on its
/// body, and one of a lone statement never compares.
fn run_floor(view: &FileView<'_>, unit: &Unit, min_size: usize) -> Option<usize> {
    if view.is_callable(unit) {
        unit_floor(view, unit.node(), min_size)
    } else if unit.nodes().iter().any(|&n| has_control(view, n)) {
        Some(min_size)
    } else {
        Some(2 * min_size)
    }
}

/// The identity of a unit as a whole. A callable is a run of one node, so its digest is that
/// node's own hash; a run of several has no node of its own, so its digest folds its
/// members' hashes in order onto a seed no single node's hash starts from.
pub(crate) fn unit_digest(f: &FileDigest, unit: &Unit) -> u64 {
    let hashes = f.subtrees();
    match unit.nodes() {
        [one] => hashes.hash(*one),
        nodes => nodes
            .iter()
            .fold(name_hash("run"), |acc, &n| fold(acc, hashes.hash(n))),
    }
}

/// Every unit in `files` large enough to compare, with its near-miss features and whether a
/// directive accepts a `metric` finding on it, file by file in corpus order.
pub fn clone_units<'a>(
    files: &'a [FileDigest],
    min_size: usize,
    metric: &str,
) -> Vec<CloneUnit<'a>> {
    files
        .par_iter()
        .map(|f| file_clone_units(f, min_size, metric))
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .collect()
}

fn file_clone_units<'a>(f: &'a FileDigest, min_size: usize, metric: &str) -> Vec<CloneUnit<'a>> {
    let view = f.view();
    let path = f.path().to_string_lossy();
    let directives = &f.suppressions().directives;
    let mut out = Vec::new();
    for unit in view.units() {
        let nodes = unit_subtrees(&view, unit);
        if run_floor(&view, unit, min_size).is_none_or(|floor| nodes.len() < floor) {
            continue;
        }
        let sequence: Vec<u64> = nodes.iter().map(|&n| f.subtrees().hash(n)).collect();
        let line = unit.firstline();
        out.push(CloneUnit {
            language: f.language(),
            location: Location::new(path.as_ref(), line, view.unit_name(unit)),
            suppressed: is_suppressed(directives, line, metric),
            sorted: sorted_prefix(&sequence),
            sequence,
            histogram: histogram_of(f.tree(), &nodes),
            digest: unit_digest(f, unit),
            size: nodes.len(),
        });
    }
    out
}

/// One side of a banded candidate query: each item's node-type histogram, its size, which
/// decides the band it lands in, and its [`sorted_prefix`], which
/// [`BandedScan::cross_candidates`] indexes.
pub struct BandedSide<'s, 'a> {
    pub histograms: Vec<&'s Histogram<'a>>,
    pub sizes: Vec<usize>,
    pub sorted: Vec<&'s [u64]>,
}

/// `floor(log2(size))`, the size band an item lands in.
fn band_of(size: usize) -> i32 {
    i32::try_from(size.max(1).ilog2()).expect("a band fits in i32")
}

/// Item indices grouped by size band, bands ascending and each in item order.
fn size_bands(sizes: &[usize]) -> BTreeMap<i32, Vec<usize>> {
    let mut bands: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for (i, &s) in sizes.iter().enumerate() {
        bands.entry(band_of(s)).or_default().push(i);
    }
    bands
}

/// A histogram as a dense vector over a shared vocabulary.
fn dense(histogram: &Histogram<'_>, vocab: &HashMap<&str, usize>) -> Vec<u32> {
    let mut v = vec![0; vocab.len()];
    for &(t, c) in histogram {
        v[vocab[t]] = c;
    }
    v
}

/// Whether two dense vectors lie within `radius` of each other in L1, stopping once the
/// running sum passes it.
fn within_l1(a: &[u32], b: &[u32], radius: f64) -> bool {
    let mut sum = 0u64;
    for (ca, cb) in a.chunks(16).zip(b.chunks(16)) {
        sum += ca
            .iter()
            .zip(cb)
            .map(|(&x, &y)| u64::from(x.abs_diff(y)))
            .sum::<u64>();
        #[allow(clippy::cast_precision_loss)] // a histogram distance is far below 2^52
        if sum as f64 > radius {
            return false;
        }
    }
    true
}

/// A banded characteristic-vector radius query between two sides: both sides, their
/// histograms as dense vectors over one vocabulary, the search items by band, and how far a
/// query reaches. `offsets` says which search bands a query band reaches, and
/// `radius_factor` times the query band's upper size bound is the inclusive L1 radius.
pub struct BandedScan<'q> {
    query: &'q BandedSide<'q, 'q>,
    search: &'q BandedSide<'q, 'q>,
    radius_factor: f64,
    offsets: &'q [i32],
    qvec: Vec<Vec<u32>>,
    svec: Vec<Vec<u32>>,
    sbands: BTreeMap<i32, Vec<usize>>,
}

impl<'q> BandedScan<'q> {
    pub fn new(
        query: &'q BandedSide<'q, 'q>,
        search: &'q BandedSide<'q, 'q>,
        radius_factor: f64,
        offsets: &'q [i32],
    ) -> Self {
        let vocab = vocabulary(query.histograms.iter().chain(&search.histograms));
        Self {
            query,
            search,
            radius_factor,
            offsets,
            qvec: query.histograms.iter().map(|h| dense(h, &vocab)).collect(),
            svec: search.histograms.iter().map(|h| dense(h, &vocab)).collect(),
            sbands: size_bands(&search.sizes),
        }
    }

    /// The candidate pairs the query proposes, each `(query index, search index)`, passed to
    /// `keep` and gathered where it returns `Some`. `admit` is asked first and a pair it
    /// refuses is never measured: a caller's cheap gates go there, so the L1 distance runs
    /// only on pairs that could still be kept. The query is exact, a brute-force scan of each
    /// band pool, so every pair within the radius is proposed; it is never a verdict.
    ///
    /// The verdict runs inside the scan rather than over a gathered list: a generous radius
    /// over a large corpus proposes hundreds of millions of pairs, far more than the few it
    /// keeps. Results come out bands ascending, queries in item order, hits in pool order, at
    /// any thread count.
    pub fn candidates<T: Send>(
        &self,
        admit: impl Fn(usize, usize) -> bool + Sync,
        keep: impl Fn(usize, usize) -> Option<T> + Sync,
    ) -> Vec<T> {
        self.run(None, admit, keep)
    }

    /// The pairs [`Self::candidates`] keeps, with only the pairs a prefix-filter index
    /// proposes measured: those sharing a token within the shorter side's prefix at
    /// `threshold`. That holds every pair a `keep` can return when `keep` refuses each pair
    /// whose [`multiset_overlap`] falls below `threshold` of the shorter side's capped length,
    /// as the library near pass's verdict does. Results come out in [`Self::candidates`]'s
    /// order. A `threshold` at or below zero keeps pairs sharing no hash at all, which no
    /// index over shared hashes can propose, so then every band pool is scanned whole.
    pub fn cross_candidates<T: Send>(
        &self,
        threshold: f64,
        admit: impl Fn(usize, usize) -> bool + Sync,
        keep: impl Fn(usize, usize) -> Option<T> + Sync,
    ) -> Vec<T> {
        if threshold > 0.0 {
            let index = info_span!("cross_index")
                .in_scope(|| CrossIndex::new(&self.query.sorted, &self.search.sorted, threshold));
            self.run(Some(&index), admit, keep)
        } else {
            self.run(None, admit, keep)
        }
    }

    /// The kept pairs of each query with its band pool, or with the part of it `index`
    /// proposes when given.
    fn run<T: Send>(
        &self,
        index: Option<&CrossIndex>,
        admit: impl Fn(usize, usize) -> bool + Sync,
        keep: impl Fn(usize, usize) -> Option<T> + Sync,
    ) -> Vec<T> {
        let mut out = Vec::new();
        for (b, asked) in size_bands(&self.query.sizes) {
            let pool: Vec<usize> = self
                .offsets
                .iter()
                .filter_map(|o| self.sbands.get(&(b + o)))
                .flatten()
                .copied()
                .collect();
            if pool.is_empty() {
                continue;
            }
            let radius = self.radius_factor * 2f64.powi(b + 1);
            let hits: Vec<Vec<T>> = asked
                .par_iter()
                .map(|&q| {
                    let reached = match index {
                        Some(index) => Cow::Owned(self.in_pool(b, &index.candidates(q))),
                        None => Cow::Borrowed(pool.as_slice()),
                    };
                    let qs = self.query.sizes[q];
                    reached
                        .iter()
                        .copied()
                        .filter(|&p| {
                            // Histogram counts sum to the size, so the size gap bounds the L1.
                            #[allow(clippy::cast_precision_loss)]
                            let gap = qs.abs_diff(self.search.sizes[p]) as f64;
                            gap <= radius
                                && admit(q, p)
                                && within_l1(&self.qvec[q], &self.svec[p], radius)
                        })
                        .filter_map(|p| keep(q, p))
                        .collect()
                })
                .collect();
            out.extend(hits.into_iter().flatten());
        }
        out
    }

    /// The ascending `candidates` in the pool of query band `b`, in the pool's order: band by
    /// band as `offsets` reaches them, each in item order.
    fn in_pool(&self, b: i32, candidates: &[usize]) -> Vec<usize> {
        self.offsets
            .iter()
            .flat_map(|&o| {
                candidates
                    .iter()
                    .copied()
                    .filter(move |&p| band_of(self.search.sizes[p]) == b + o)
            })
            .collect()
    }
}

/// How many nodes two histograms share by type, counting repeats. Equal subtree hashes mean
/// equal root types, so this bounds the shared hash multiset, and with it `|LCS|`, from
/// above. It reads whole histograms where the LCS reads capped prefixes, which only loosens
/// it. A merge over a few dozen types, so it runs before the multiset merge over hundreds.
pub(crate) fn type_overlap(a: &Histogram<'_>, b: &Histogram<'_>) -> usize {
    let (mut i, mut j, mut shared) = (0, 0, 0u32);
    while i < a.len() && j < b.len() {
        match a[i].0.cmp(b[j].0) {
            std::cmp::Ordering::Equal => {
                shared += a[i].1.min(b[j].1);
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    shared as usize
}

/// Whether two units' capped lengths leave room for `threshold`: `|LCS|` is at most the
/// shorter length, so a pair whose size ratio is under the threshold can never clear it.
fn sizes_compatible(a: &CloneUnit<'_>, b: &CloneUnit<'_>, threshold: f64) -> bool {
    let la = capped_length(&a.sequence);
    let lb = capped_length(&b.sequence);
    let denom = la.max(lb);
    denom > 0 && ratio(la.min(lb), denom) >= threshold
}

/// The near-miss similarity of two clone units, or zero when a bound on `|LCS|` already
/// rules a clone out, cheaper than the LCS itself: the size ratio, the shared node types,
/// then the shared hash multiset.
///
/// Each bound is divided by the verdict's own denominator rather than compared against
/// `threshold * denom`, because the two disagree in floating point: `0.55 * 100` is
/// `55.00000000000001`, so a bound of exactly 55 would skip a pair `55 / 100` clears.
pub fn pair_similarity(a: &CloneUnit<'_>, b: &CloneUnit<'_>, threshold: f64) -> f64 {
    pair_similarity_in(a, b, threshold, None)
}

/// [`pair_similarity`] with the LCS counted in `pairs` when given.
fn pair_similarity_in(
    a: &CloneUnit<'_>,
    b: &CloneUnit<'_>,
    threshold: f64,
    pairs: Option<&PairCache>,
) -> f64 {
    if !sizes_compatible(a, b, threshold) {
        return 0.0;
    }
    let denom = capped_length(&a.sequence).max(capped_length(&b.sequence));
    if ratio(type_overlap(&a.histogram, &b.histogram).min(denom), denom) < threshold {
        return 0.0;
    }
    if ratio(multiset_overlap(&a.sorted, &b.sorted), denom) < threshold {
        return 0.0;
    }
    if let Some(pairs) = pairs {
        pairs.evaluations.fetch_add(1, Ordering::Relaxed);
    }
    ratio(lcs_length(&a.sequence, &b.sequence), denom)
}

/// Units sharing a [`UnitKey`], in order of their first member, which stands for the rest.
pub(super) struct KeyClasses {
    pub(super) keys: Vec<UnitKey>,
    pub(super) members: Vec<Vec<usize>>,
}

impl KeyClasses {
    pub(super) fn new(units: &[CloneUnit<'_>], idxs: &[usize]) -> Self {
        let keys: Vec<UnitKey> = idxs.par_iter().map(|&i| unit_key(&units[i])).collect();
        let mut class_of: HashMap<UnitKey, usize> = HashMap::new();
        let mut classes = Self {
            keys: Vec::new(),
            members: Vec::new(),
        };
        for (&key, &i) in keys.iter().zip(idxs) {
            let c = *class_of.entry(key).or_insert_with(|| {
                classes.keys.push(key);
                classes.members.push(Vec::new());
                classes.keys.len() - 1
            });
            classes.members[c].push(i);
        }
        classes
    }

    fn rep<'u, 'a>(&self, units: &'u [CloneUnit<'a>], c: usize) -> &'u CloneUnit<'a> {
        &units[self.members[c][0]]
    }
}

/// One language's key classes as a scan compares them: which classes are `fresh`, the
/// settings every verdict reads, and each class's size band and dense histogram.
pub(super) struct ClassScan<'s, 'a> {
    units: &'s [CloneUnit<'a>],
    classes: &'s KeyClasses,
    fresh: &'s [bool],
    threshold: f64,
    radius_factor: f64,
    pairs: Option<&'s PairCache>,
    window: BandWindow,
    vectors: DenseVectors,
}

impl<'s, 'a> ClassScan<'s, 'a> {
    pub(super) fn new(
        units: &'s [CloneUnit<'a>],
        classes: &'s KeyClasses,
        fresh: &'s [bool],
        VerdictSettings {
            threshold,
            radius_factor,
        }: VerdictSettings,
    ) -> Self {
        let histograms: Vec<&Histogram<'_>> = (0..classes.keys.len())
            .map(|c| &classes.rep(units, c).histogram)
            .collect();
        Self {
            units,
            classes,
            fresh,
            threshold,
            radius_factor,
            pairs: None,
            window: BandWindow::new(units, classes),
            vectors: DenseVectors::new(&histograms),
        }
    }

    /// This scan counting the LCS lengths it measures in `pairs` when given.
    #[must_use]
    pub(super) fn with_pairs(mut self, pairs: Option<&'s PairCache>) -> Self {
        self.pairs = pairs;
        self
    }

    /// The confirmed pairs `(a, b, similarity)`, `a < b`, of key classes with at least one
    /// fresh member. A fresh class is compared with the classes of its own band, the band
    /// above, and the kept classes of the band below; a pair of fresh classes is taken once,
    /// from the lower band's member, or the earlier one within a band. The radius is the lower
    /// band's, as the lower member's query would read it.
    ///
    /// A [`PrefixIndex`] proposes the classes each fresh class is compared with. It proposes
    /// every class whose verdict could clear the threshold, so the pairs are those
    /// [`Self::window_pairs`] confirms, in the same order. A threshold at or below zero
    /// confirms pairs sharing no hash at all, which no index over shared hashes can propose, so
    /// then the window is compared whole.
    pub(super) fn confirmed_pairs(&self) -> Vec<(usize, usize, f64)> {
        if self.threshold > 0.0 {
            let sorted: Vec<&[u64]> = (0..self.classes.keys.len())
                .map(|c| self.classes.rep(self.units, c).sorted.as_slice())
                .collect();
            let index =
                info_span!("prefix_index").in_scope(|| PrefixIndex::new(&sorted, self.threshold));
            self.verdicts(|q| self.window.proposed(q, index.candidates(q)))
        } else {
            self.window_pairs()
        }
    }

    /// The confirmed pairs comparing every fresh class with its whole band window: the scan
    /// the index replaced, and its oracle in the tests.
    fn window_pairs(&self) -> Vec<(usize, usize, f64)> {
        self.verdicts(|q| self.window.whole(q))
    }

    /// The verdicts on the classes `propose` names for each fresh class, a subset of its band
    /// window in that window's order that holds every class its verdict could confirm.
    fn verdicts(&self, propose: impl Fn(usize) -> Vec<usize> + Sync) -> Vec<(usize, usize, f64)> {
        let queries: Vec<usize> = (0..self.fresh.len()).filter(|&c| self.fresh[c]).collect();
        let _span = info_span!("verdicts").entered();
        let hits: Vec<Vec<(usize, usize, f64)>> = queries
            .par_iter()
            .map(|&q| {
                propose(q)
                    .into_iter()
                    .filter_map(|p| self.verdict(q, p))
                    .collect()
            })
            .collect();
        hits.into_iter().flatten().collect()
    }

    /// The pair of fresh class `q` and class `p` when it is `q`'s to take and clears the
    /// threshold, as `(a, b, similarity)` with `a < b`.
    fn verdict(&self, q: usize, p: usize) -> Option<(usize, usize, f64)> {
        let (b, pb) = (self.window.band(q), self.window.band(p));
        let below_fresh = pb == b - 1 && self.fresh[p];
        let earlier_fresh_peer = self.fresh[p] && pb == b && p < q;
        if p == q || below_fresh || earlier_fresh_peer {
            return None;
        }
        let radius = self.radius_factor * 2f64.powi(b.min(pb) + 1);
        let score = self.similarity(q, p, radius)?;
        (score >= self.threshold).then_some((q.min(p), q.max(p), score))
    }

    /// The similarity of two classes' representatives, or `None` when the candidate filter
    /// refuses them: a size gap or histogram L1 distance past `radius`, equal digests, or
    /// sizes the threshold rules out.
    fn similarity(&self, q: usize, p: usize, radius: f64) -> Option<f64> {
        let (a, b) = (
            self.classes.rep(self.units, q),
            self.classes.rep(self.units, p),
        );
        // Histogram counts sum to the size, so the size gap bounds the L1.
        #[allow(clippy::cast_precision_loss)] // a node count is far below 2^52
        let gap = a.size.abs_diff(b.size) as f64;
        if gap > radius
            || a.digest == b.digest
            || !sizes_compatible(a, b, self.threshold)
            || !within_l1(self.vectors.row(q), self.vectors.row(p), radius)
        {
            return None;
        }
        Some(pair_similarity_in(a, b, self.threshold, self.pairs))
    }
}

/// Each class's size and size band, and the classes grouped by band: the window of bands a
/// class is compared across.
struct BandWindow {
    sizes: Vec<usize>,
    bands: BTreeMap<i32, Vec<usize>>,
}

impl BandWindow {
    fn new(units: &[CloneUnit<'_>], classes: &KeyClasses) -> Self {
        let sizes: Vec<usize> = (0..classes.keys.len())
            .map(|c| classes.rep(units, c).size)
            .collect();
        let bands = size_bands(&sizes);
        Self { sizes, bands }
    }

    fn band(&self, c: usize) -> i32 {
        band_of(self.sizes[c])
    }

    /// Every class in `q`'s band, the band below or the band above, bands ascending and
    /// classes in index order.
    fn whole(&self, q: usize) -> Vec<usize> {
        let b = self.band(q);
        self.bands
            .range(b - 1..=b + 1)
            .flat_map(|(_, cs)| cs.iter().copied())
            .collect()
    }

    /// The `candidates` within one band of `q`'s, in [`Self::whole`]'s order.
    fn proposed(&self, q: usize, mut candidates: Vec<usize>) -> Vec<usize> {
        let b = self.band(q);
        candidates.retain(|&p| self.band(p).abs_diff(b) <= 1);
        candidates.sort_unstable_by_key(|&p| (self.band(p), p));
        candidates
    }
}

/// Every node type `histograms` hold, numbered in first-seen order.
fn vocabulary<'h, 't: 'h>(
    histograms: impl IntoIterator<Item = &'h &'h Histogram<'t>>,
) -> HashMap<&'t str, usize> {
    let mut vocab = HashMap::new();
    for h in histograms {
        for &(t, _) in *h {
            let next = vocab.len();
            vocab.entry(t).or_insert(next);
        }
    }
    vocab
}

/// Every class's histogram as a dense vector over the types any of them holds, one row per
/// class, so an L1 distance is a linear scan that can stop early.
struct DenseVectors {
    width: usize,
    rows: Vec<u32>,
}

impl DenseVectors {
    fn new(histograms: &[&Histogram<'_>]) -> Self {
        let vocab = vocabulary(histograms);
        let width = vocab.len();
        let mut rows = vec![0; histograms.len() * width];
        rows.par_chunks_mut(width.max(1))
            .zip(histograms)
            .for_each(|(row, h)| {
                for &(t, c) in *h {
                    row[vocab[t]] = c;
                }
            });
        Self { width, rows }
    }

    fn row(&self, c: usize) -> &[u32] {
        &self.rows[c * self.width..(c + 1) * self.width]
    }
}

/// The `:near_duplicate` pass, always on.
pub struct NearClones;

impl CorpusPass for NearClones {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        cx.near_clones().to_vec()
    }
}

/// The corpus's units clustered into near-miss groups, never across languages. Each group of
/// units joined by pairs at or above `threshold` is one `:near_duplicate` at the `High` band,
/// its value the weakest pairwise similarity in the group as a percent. A pair of exact
/// clones is left to `:duplicate`. A finding is suppressed only when every member carries a
/// `deadhead-ignore: near_duplicate` directive. Larger clusters come first, then by first site.
/// With `pairs`, only units the last scan through it did not hold are queried, which
/// changes no result.
pub fn cluster_near_duplicates(
    files: &[FileDigest],
    settings: NearSettings,
    pairs: Option<&PairCache>,
) -> Vec<Finding> {
    let stores = PairStores {
        memory: pairs,
        disk: None,
    };
    cluster_near_duplicates_in(files, settings, stores)
}

/// What a near-miss scan is tuned by: the unit floor, the similarity cutoff and the
/// candidate filter's radius factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearSettings {
    pub min_size: usize,
    pub threshold: f64,
    pub radius_factor: f64,
}

impl NearSettings {
    /// The two settings a pair's verdict reads.
    pub(super) fn verdict(self) -> VerdictSettings {
        VerdictSettings {
            threshold: self.threshold,
            radius_factor: self.radius_factor,
        }
    }
}

/// What decides one pair's verdict besides its two units: the similarity cutoff and the
/// candidate filter's radius factor.
#[derive(Clone, Copy)]
pub(super) struct VerdictSettings {
    pub(super) threshold: f64,
    pub(super) radius_factor: f64,
}

impl VerdictSettings {
    /// The settings as bits, which key the pairs a scan keeps.
    pub(super) fn bits(self) -> (u64, u64) {
        (self.threshold.to_bits(), self.radius_factor.to_bits())
    }
}

/// [`cluster_near_duplicates`], reading and writing each language's pairs in `stores`.
pub(crate) fn cluster_near_duplicates_in(
    files: &[FileDigest],
    settings: NearSettings,
    stores: PairStores<'_>,
) -> Vec<Finding> {
    let units = info_span!("clone_units")
        .in_scope(|| clone_units(files, settings.min_size, relational::NEAR_DUPLICATE));
    let near_pairs = info_span!("near_pairs").entered();
    let mut by_language: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, u) in units.iter().enumerate() {
        by_language.entry(u.language).or_default().push(i);
    }
    let edges: Vec<(usize, usize, f64)> = by_language
        .values()
        .flat_map(|idxs| near_miss_edges(&units, idxs, settings.verdict(), stores))
        .collect();
    drop(near_pairs);

    let mut findings: Vec<Finding> = near_groups(units.len(), &edges)
        .into_values()
        .map(|(members, weakest)| near_finding(&units, members, weakest))
        .collect();
    findings.sort_by(|a, b| {
        b.locations.len().cmp(&a.locations.len()).then_with(|| {
            let (x, y) = (&a.locations[0], &b.locations[0]);
            (&x.file, x.line).cmp(&(&y.file, y.line))
        })
    });
    findings
}

/// The groups `edges` join among `n` units, keyed by their union-find root: each group's
/// members and the weakest similarity among its edges.
fn near_groups(n: usize, edges: &[(usize, usize, f64)]) -> BTreeMap<usize, (BTreeSet<usize>, f64)> {
    let mut parent: Vec<usize> = (0..n).collect();
    for &(a, b, _) in edges {
        let (ra, rb) = (
            union_find::find(&mut parent, a),
            union_find::find(&mut parent, b),
        );
        parent[ra] = rb;
    }
    let mut groups: BTreeMap<usize, (BTreeSet<usize>, f64)> = BTreeMap::new();
    for &(a, b, score) in edges {
        let r = union_find::find(&mut parent, a);
        let (members, weakest) = groups.entry(r).or_insert((BTreeSet::new(), score));
        members.extend([a, b]);
        *weakest = weakest.min(score);
    }
    groups
}

/// The `:near_duplicate` finding for one group of `units`, its sites in file and line order
/// and its value the `weakest` similarity as a percent.
fn near_finding(units: &[CloneUnit<'_>], members: BTreeSet<usize>, weakest: f64) -> Finding {
    let mut idxs: Vec<usize> = members.into_iter().collect();
    idxs.sort_by(|&i, &j| {
        let (a, b) = (&units[i].location, &units[j].location);
        (&a.file, a.line).cmp(&(&b.file, b.line))
    });
    #[allow(clippy::cast_possible_truncation)] // a percent
    let value = (100.0 * weakest).round_ties_even() as i64;
    let mut locations: Vec<Location> = idxs.iter().map(|&i| units[i].location.clone()).collect();
    let accepted: Vec<bool> = idxs.iter().map(|&i| units[i].suppressed).collect();
    let suppressed = accept_every(&mut locations, &accepted);
    Finding {
        metric: relational::NEAR_DUPLICATE.to_owned(),
        kind: FindingKind::Flag,
        value: Some(value),
        absolute: Band::High,
        percentile: None,
        suppressed,
        locations,
        distance: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clones::test_corpus::{Rng, fixture_files, generated};

    /// Asserts the index proposes what the scan finds, over every class fresh and over
    /// fresh masks that leave kept classes in every band.
    fn assert_same_pairs(units: &[CloneUnit<'_>], threshold: f64, radius_factor: f64) {
        let idxs: Vec<usize> = (0..units.len()).collect();
        let classes = KeyClasses::new(units, &idxs);
        let n = classes.keys.len();
        let mut rng = Rng(n as u64 + 1);
        let masks = [
            vec![true; n],
            (0..n).map(|c| c % 2 == 0).collect(),
            (0..n).map(|_| rng.below(4) == 0).collect(),
        ];
        for fresh in masks {
            let settings = VerdictSettings {
                threshold,
                radius_factor,
            };
            let scan = ClassScan::new(units, &classes, &fresh, settings);
            assert_eq!(
                scan.confirmed_pairs(),
                scan.window_pairs(),
                "threshold {threshold}, radius {radius_factor}"
            );
        }
    }

    #[test]
    fn the_prefix_index_finds_the_pairs_the_band_scan_finds_on_a_generated_corpus() {
        let units = generated();
        for (threshold, radius_factor) in [(0.85, 0.5), (0.85, 2.0), (0.95, 0.5), (1.0, 0.5)] {
            assert_same_pairs(&units, threshold, radius_factor);
        }
        // A low cutoff measures nearly every pair, so it reads the small units alone.
        let small: Vec<CloneUnit<'_>> = units.iter().filter(|u| u.size < 70).cloned().collect();
        for threshold in [0.5, 0.0] {
            assert_same_pairs(&small, threshold, 0.5);
        }
        let classes = KeyClasses::new(&units, &(0..units.len()).collect::<Vec<_>>());
        let fresh = vec![true; classes.keys.len()];
        let settings = VerdictSettings {
            threshold: 0.85,
            radius_factor: 0.5,
        };
        let found = ClassScan::new(&units, &classes, &fresh, settings).confirmed_pairs();
        assert!(found.len() > 20, "{}", found.len());
    }

    #[test]
    fn the_prefix_index_finds_the_pairs_the_band_scan_finds_on_the_fixtures() {
        for (language, extension) in [("julia", "jl"), ("python", "py")] {
            let files = fixture_files(language, extension);
            for min_size in [3, 10] {
                let units = clone_units(&files, min_size, relational::NEAR_DUPLICATE);
                assert!(units.len() > 10, "{language}: {}", units.len());
                for threshold in [0.85, 0.6] {
                    assert_same_pairs(&units, threshold, 0.5);
                }
            }
        }
    }
}
