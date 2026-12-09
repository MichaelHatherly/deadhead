//! AllPairs prefix filtering over capped subtree-hash multisets, which proposes the pairs both
//! near-miss passes measure. Each hash is a token per occurrence, `(hash, k)` for its `k`th
//! repeat, so two multisets share as many tokens as [`multiset_overlap`] counts. Tokens are
//! ranked rarest first across everything indexed, and a set's prefix is the shortest run of
//! its ranked tokens that any partner its verdict could confirm must meet.
//!
//! The lemma both indexes rest on: when two multisets share `o` tokens, the rarest token
//! they share sits within the first `l - o + 1` ranked tokens of each side, `l` that side's
//! size, since the other `o - 1` shared tokens all rank after it. A verdict that needs
//! `o >= need(l)` of a side therefore meets that side's first `l - need(l) + 1` tokens.
//!
//! [`multiset_overlap`]: super::multiset_overlap

use rayon::prelude::*;

use super::near::ratio;

/// Each set's tokens as ranks, ascending, so a prefix of the list is its rarest tokens, and
/// how many distinct tokens the sets hold. Ranks order tokens by how many sets' tokens they
/// are, then by the token, a total order that no thread count moves.
fn ranked(sorted: &[&[u64]]) -> (Vec<Vec<u32>>, usize) {
    let tokens: Vec<Vec<(u64, u32)>> = sorted.par_iter().map(|s| occurrences(s)).collect();
    let mut all: Vec<(u64, u32)> = tokens.iter().flatten().copied().collect();
    all.par_sort_unstable();
    let mut distinct: Vec<(u64, u32)> = Vec::new();
    let mut frequency: Vec<u32> = Vec::new();
    for t in all {
        if distinct.last() == Some(&t) {
            *frequency.last_mut().expect("a count per token") += 1;
        } else {
            distinct.push(t);
            frequency.push(1);
        }
    }
    let mut order: Vec<u32> = (0..to_u32(distinct.len())).collect();
    order.par_sort_unstable_by_key(|&i| (frequency[i as usize], distinct[i as usize]));
    let mut rank = vec![0u32; distinct.len()];
    for (r, &i) in order.iter().enumerate() {
        rank[i as usize] = to_u32(r);
    }
    let ranks = tokens
        .par_iter()
        .map(|ts| {
            let mut ranks: Vec<u32> = ts
                .iter()
                .map(|t| rank[distinct.binary_search(t).expect("an indexed token")])
                .collect();
            ranks.sort_unstable();
            ranks
        })
        .collect();
    (ranks, distinct.len())
}

/// A sorted multiset as tokens, each hash paired with how many times it already occurred.
fn occurrences(sorted: &[u64]) -> Vec<(u64, u32)> {
    let mut out: Vec<(u64, u32)> = Vec::with_capacity(sorted.len());
    for &h in sorted {
        let k = match out.last() {
            Some(&(prev, k)) if prev == h => k + 1,
            _ => 0,
        };
        out.push((h, k));
    }
    out
}

/// The least shared count `k` with `ratio(k, l)` at or above `threshold`, or `l + 1` when no
/// count up to `l` reaches it.
fn need(l: usize, threshold: f64) -> usize {
    (0..=l)
        .find(|&k| l > 0 && ratio(k, l) >= threshold)
        .unwrap_or(l + 1)
}

/// The tokens of `ranks` a partner sharing `need(l)` of them must meet, `l` its length.
fn prefix(ranks: &[u32], threshold: f64) -> &[u32] {
    let l = ranks.len();
    &ranks[..(l + 1).saturating_sub(need(l, threshold))]
}

/// A count that indexes a set or a token, which a corpus holds far fewer than 2^32 of.
fn to_u32(n: usize) -> u32 {
    u32::try_from(n).expect("fewer than 2^32 sets and tokens")
}

/// Which sets hold each token rank, as one array sliced by offsets.
struct Postings {
    offsets: Vec<usize>,
    postings: Vec<u32>,
}

impl Postings {
    /// The postings of `lists`, one rank list per set, over `tokens` distinct ranks.
    fn new<'r>(lists: impl Iterator<Item = &'r [u32]>, tokens: usize) -> Self {
        let mut entries: Vec<(u32, u32)> = lists
            .enumerate()
            .flat_map(|(c, ranks)| ranks.iter().map(move |&r| (r, to_u32(c))))
            .collect();
        entries.par_sort_unstable();
        let mut offsets = vec![0; tokens + 1];
        for &(r, _) in &entries {
            offsets[r as usize + 1] += 1;
        }
        for r in 0..tokens {
            offsets[r + 1] += offsets[r];
        }
        let postings = entries.into_iter().map(|(_, c)| c).collect();
        Self { offsets, postings }
    }

    /// The sets holding rank `r`, ascending.
    fn of(&self, r: u32) -> impl Iterator<Item = usize> + '_ {
        let r = r as usize;
        self.postings[self.offsets[r]..self.offsets[r + 1]]
            .iter()
            .map(|&c| c as usize)
    }
}

/// The distinct sets `hits` names, ascending.
fn distinct(hits: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut out: Vec<usize> = hits.collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A prefix-filter index over one corpus's capped hash multisets, for a verdict that reads
/// `|LCS|` against the longer side. The shared count must reach `need(l)` of the longer
/// length, and so of either side's own length `l`, so by the lemma every pair the verdict
/// confirms shares a token of both sides' prefixes, and each set indexes its prefix alone.
pub(super) struct PrefixIndex {
    prefixes: Vec<Vec<u32>>,
    postings: Postings,
}

impl PrefixIndex {
    pub(super) fn new(sorted: &[&[u64]], threshold: f64) -> Self {
        let (ranks, tokens) = ranked(sorted);
        let prefixes: Vec<Vec<u32>> = ranks
            .into_par_iter()
            .map(|r| prefix(&r, threshold).to_vec())
            .collect();
        let postings = Postings::new(prefixes.iter().map(Vec::as_slice), tokens);
        Self { prefixes, postings }
    }

    /// Every set sharing a prefix token with set `q`, `q` included, ascending.
    pub(super) fn candidates(&self, q: usize) -> Vec<usize> {
        distinct(self.prefixes[q].iter().flat_map(|&r| self.postings.of(r)))
    }
}

/// A prefix-filter index from a query corpus into a search corpus, for a verdict that reads
/// `|LCS|` against the shorter side, as the library near pass does.
///
/// The shared count must reach `need(m)` of the shorter length `m` alone, which says nothing
/// about the longer side: a short library function inside a long project function shares
/// few of the long side's tokens. So only the shorter side's prefix is sure to hold the
/// rarest shared token, and the longer side may hold it anywhere. Which side is shorter
/// varies pair by pair, so the index covers both: a query meets the search sets whose
/// prefix holds any of its tokens, and the search sets holding any token of its own prefix.
/// Every pair the verdict confirms is one of the two. Each prefix is read at its own
/// length, the bound the verdict sets when that side is the shorter.
pub(super) struct CrossIndex {
    queries: Vec<Vec<u32>>,
    threshold: f64,
    prefixes: Postings,
    sets: Postings,
}

impl CrossIndex {
    pub(super) fn new(query: &[&[u64]], search: &[&[u64]], threshold: f64) -> Self {
        let both: Vec<&[u64]> = query.iter().chain(search).copied().collect();
        let (mut queries, tokens) = ranked(&both);
        let search = queries.split_off(query.len());
        Self {
            prefixes: Postings::new(search.iter().map(|r| prefix(r, threshold)), tokens),
            sets: Postings::new(search.iter().map(Vec::as_slice), tokens),
            queries,
            threshold,
        }
    }

    /// Every search set that query `q` shares a token with in the shorter side's prefix,
    /// whichever side that is, ascending.
    pub(super) fn candidates(&self, q: usize) -> Vec<usize> {
        let ranks = &self.queries[q];
        let into_theirs = ranks.iter().flat_map(|&r| self.prefixes.of(r));
        let into_ours = prefix(ranks, self.threshold)
            .iter()
            .flat_map(|&r| self.sets.of(r));
        distinct(into_theirs.chain(into_ours))
    }
}
