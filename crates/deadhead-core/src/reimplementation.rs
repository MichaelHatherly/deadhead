//! Reimplementation candidates. A helper rewritten with a different shape shares no subtree
//! with the original, so the clone passes miss it, but it usually keeps the original's
//! vocabulary: the same callees, the same domain words in its identifiers. This pass
//! fingerprints each function's names, weighs each term by its rarity in the scanned
//! corpus, and pairs functions whose shared rare vocabulary dominates their combined
//! vocabulary.
//!
//! Names and counts only: no types, no dispatch, no pretrained weights, and the rarity table
//! is rebuilt from the corpus on every scan. The evidence is vocabulary rather than
//! structure, so a finding is a proposal and the pass is off by default, enabled with
//! `[rules] reimplementation = true`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rayon::prelude::*;

use crate::clones::rank_clones;
use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::graph_edges::{UnitLookup, callees_by_unit};
use crate::query_index::ConceptName;
use crate::report::{Band, Finding, FindingKind, Location};
use crate::rules::relational;
use crate::suppress::is_suppressed;

/// Rare terms two units must share before they become a candidate pair. One shared rare
/// term is a coincidence; two start to look like the same vocabulary.
pub const MIN_SHARED_RARE: u32 = 2;

/// The smaller of a pair may be no less than this fraction of the larger. Below it the pair
/// is a fragment against a whole, not a reimplementation, as the near pass's length
/// prefilter also holds.
pub const REIMPL_SIZE_RATIO: f64 = 0.5;

/// The document frequency up to which a term is rare and so carries pairing evidence: 2% of
/// the language's units, floored at 2 so a thin corpus still pairs. A term in one unit can
/// pair nothing.
pub fn rare_df_cap(units: usize) -> usize {
    units.div_ceil(50).max(2)
}

/// The lowercase word fragments of one identifier, split on characters other than ASCII
/// letters and digits and on camel-case boundaries, acronyms kept whole (`parseHTTPResponse`
/// splits to `parse`, `http`, `response`). Single characters and all-digit fragments drop
/// out, too generic to carry vocabulary.
pub fn subtokens(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |frag: &str| {
        if frag.len() > 1 && !frag.bytes().all(|b| b.is_ascii_digit()) {
            out.push(frag.to_ascii_lowercase());
        }
    };
    for run in name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|r| !r.is_empty())
    {
        let mut start = 0;
        for i in (1..run.len()).filter(|&i| camel_boundary(run.as_bytes(), i)) {
            push(&run[start..i]);
            start = i;
        }
        push(&run[start..]);
    }
    out
}

/// Whether a camel-case word starts at byte `i` of the ASCII alphanumeric run `b`: a
/// capital after a lowercase letter or a digit, or the last capital of an acronym followed
/// by a lowercase letter.
fn camel_boundary(b: &[u8], i: usize) -> bool {
    let (prev, here) = (b[i - 1], b[i]);
    let lower_to_upper =
        (prev.is_ascii_lowercase() || prev.is_ascii_digit()) && here.is_ascii_uppercase();
    let acronym_end = prev.is_ascii_uppercase()
        && here.is_ascii_uppercase()
        && b.get(i + 1).is_some_and(u8::is_ascii_lowercase);
    lower_to_upper || acronym_end
}

/// One function carried through reimplementation detection: where it is, whether an author
/// accepted a finding on it, its name, its distinct callee names, its fingerprint `terms`
/// (callees namespaced `c:`, plus identifier subtokens), its exact structural `digest` and
/// its `size` in named nodes.
#[derive(Clone, Debug)]
pub struct ReimplUnit<'a> {
    pub language: &'a str,
    pub location: Location,
    pub suppressed: bool,
    pub name: &'a str,
    pub callees: BTreeSet<&'a str>,
    pub terms: BTreeSet<String>,
    pub digest: u64,
    pub size: usize,
}

/// Every callable of `files` at or above `min_size` named nodes, fingerprinted, file by file
/// in corpus order. An identifier's subtokens belong to the innermost callable holding it,
/// so a nested callable's vocabulary is its own and not its host's. Callee names arrive
/// namespaced, so a whole-callee match and a coincidental subtoken never share one rarity
/// count.
pub fn reimpl_units(files: &[FileDigest], min_size: usize) -> Vec<ReimplUnit<'_>> {
    files
        .par_iter()
        .map(|f| file_units(f, min_size))
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .collect()
}

fn file_units(f: &FileDigest, min_size: usize) -> Vec<ReimplUnit<'_>> {
    let view = f.view();
    let units = view.units();
    if units.is_empty() {
        return Vec::new();
    }
    let lookup = UnitLookup::new(view);
    let callees = callees_by_unit(&view);
    let mut idents = vec![BTreeSet::new(); units.len()];
    for &n in view.index[ConceptName::Name].nodes() {
        if let Some(ui) = lookup.containing_callable(&view.flat.byte_range(n), None) {
            idents[ui].extend(subtokens(view.flat.text(n, view.source)));
        }
    }
    let path = f.path().to_string_lossy();
    let directives = &f.suppressions().directives;
    let mut out = Vec::new();
    for ((unit, callees), words) in units.iter().zip(callees).zip(idents) {
        let root = unit.node();
        let size = f.subtrees().size(root);
        if !view.is_callable(unit) || size < min_size {
            continue;
        }
        let mut terms: BTreeSet<String> = callees.iter().map(|c| format!("c:{c}")).collect();
        terms.extend(words);
        let line = unit.firstline();
        let name = view.unit_name(unit);
        out.push(ReimplUnit {
            language: f.language(),
            location: Location::new(path.as_ref(), line, name),
            suppressed: is_suppressed(directives, line, relational::REIMPLEMENTATION),
            name,
            callees,
            terms,
            digest: f.subtrees().hash(root),
            size,
        });
    }
    out
}

/// One language's fingerprints with each term interned to an id, ids in term order, and the
/// rarity statistics over them. IDF is smoothed, `log2((N + 1) / (df + 1))`, so a term in
/// every unit weighs near zero and a hapax weighs most. The rare terms are those with
/// `2 <= df <= rare_df_cap(N)`, concentrated enough to carry pairing evidence.
#[derive(Clone, Debug)]
pub struct Vocabulary {
    terms: Vec<String>,
    idf: Vec<f64>,
    rare: Vec<bool>,
    units: Vec<Vec<u32>>,
}

impl Vocabulary {
    pub fn new<'s>(sets: impl IntoIterator<Item = &'s BTreeSet<String>>) -> Self {
        let sets: Vec<&BTreeSet<String>> = sets.into_iter().collect();
        let mut all: Vec<&str> = sets
            .iter()
            .flat_map(|s| s.iter().map(String::as_str))
            .collect();
        all.sort_unstable();
        all.dedup();
        let ids: HashMap<&str, u32> = all
            .iter()
            .enumerate()
            .map(|(i, &t)| (t, u32::try_from(i).expect("term ids fit in u32")))
            .collect();
        let units: Vec<Vec<u32>> = sets
            .iter()
            .map(|s| s.iter().map(|t| ids[t.as_str()]).collect())
            .collect();
        let mut df = vec![0usize; all.len()];
        for &t in units.iter().flatten() {
            df[t as usize] += 1;
        }
        let n = as_f64(units.len());
        let cap = rare_df_cap(units.len());
        Self {
            terms: all.into_iter().map(str::to_owned).collect(),
            idf: df
                .iter()
                .map(|&d| ((n + 1.0) / (as_f64(d) + 1.0)).log2())
                .collect(),
            rare: df.iter().map(|&d| (2..=cap).contains(&d)).collect(),
            units,
        }
    }

    /// How many distinct terms the units hold.
    pub fn len(&self) -> usize {
        self.terms.len()
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// The term an id names.
    pub fn term(&self, id: usize) -> &str {
        &self.terms[id]
    }

    /// Each unit's term ids, ascending, in the order the sets were given.
    pub fn units(&self) -> &[Vec<u32>] {
        &self.units
    }

    /// A term's IDF, or `None` for a term no unit holds.
    pub fn idf(&self, term: &str) -> Option<f64> {
        let id = self.terms.binary_search_by(|t| t.as_str().cmp(term)).ok()?;
        Some(self.idf[id])
    }

    /// Each unit's IDF mass, the sum of its terms' IDF.
    pub fn masses(&self) -> Vec<f64> {
        self.units
            .iter()
            .map(|terms| terms.iter().map(|&t| self.idf[t as usize]).sum())
            .collect()
    }

    /// The rare terms, in term order.
    pub fn rare_terms(&self) -> Vec<&str> {
        self.terms
            .iter()
            .zip(&self.rare)
            .filter(|&(_, &r)| r)
            .map(|(t, _)| t.as_str())
            .collect()
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "unit and node counts stay far below 2^52"
)]
fn as_f64(n: usize) -> f64 {
    n as f64
}

/// Candidate pairs `(i, j)`, `i < j`, from an inverted index over the terms `rare` marks:
/// the pairs sharing at least [`MIN_SHARED_RARE`] of them, sorted. A score is zero unless a
/// pair shares vocabulary, so the posting lists enumerate the pairs that can pass, and the
/// rarity cap bounds each list.
pub fn reimpl_candidates(units: &[Vec<u32>], rare: &[bool]) -> Vec<(usize, usize)> {
    candidate_pairs(units, rare, |i, j| Some((i, j)))
}

/// [`reimpl_candidates`] with each pair passed to `keep` as it is found, gathered where
/// `keep` returns `Some`, in pair order. Each unit counts its shared rare terms against
/// every later unit in one sweep of its posting lists, in parallel over units.
fn candidate_pairs<T: Send>(
    units: &[Vec<u32>],
    rare: &[bool],
    keep: impl Fn(usize, usize) -> Option<T> + Sync,
) -> Vec<T> {
    let posting = rare_postings(units, rare);
    (0..units.len())
        .into_par_iter()
        .map_init(
            || (vec![0u32; units.len()], Vec::new()),
            |(shared, touched), i| {
                for &t in &units[i] {
                    let list = &posting[t as usize];
                    let later = list.partition_point(|&j| j <= i);
                    for &j in &list[later..] {
                        if shared[j] == 0 {
                            touched.push(j);
                        }
                        shared[j] += 1;
                    }
                }
                touched.sort_unstable();
                let mut out = Vec::new();
                for j in touched.drain(..) {
                    if std::mem::take(&mut shared[j]) >= MIN_SHARED_RARE
                        && let Some(kept) = keep(i, j)
                    {
                        out.push(kept);
                    }
                }
                out
            },
        )
        .flatten_iter()
        .collect()
}

/// The IDF-weighted Jaccard of two ascending term-id lists: the shared IDF mass over the
/// combined IDF mass. Symmetric, in `[0, 1]`, and explainable as the fraction of the pair's
/// distinctive vocabulary they share. Two empty lists score `0.0`.
pub fn reimpl_score(a: &[u32], b: &[u32], idf: &[f64]) -> f64 {
    let weight = |t: u32| idf[t as usize];
    let (mut i, mut j) = (0, 0);
    let (mut shared, mut combined) = (0.0, 0.0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Equal => {
                shared += weight(a[i]);
                combined += weight(a[i]);
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => {
                combined += weight(a[i]);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                combined += weight(b[j]);
                j += 1;
            }
        }
    }
    combined += a[i..]
        .iter()
        .chain(&b[j..])
        .map(|&t| weight(t))
        .sum::<f64>();
    if combined == 0.0 {
        0.0
    } else {
        shared / combined
    }
}

/// An upper bound on [`reimpl_score`] from the two units' IDF masses: the shared mass is at
/// most the smaller, the combined mass at least the larger. Exact up to float rounding, so a
/// pair is skipped on it only by a margin no summation order could close.
fn score_bound(a: f64, b: f64) -> f64 {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    if hi == 0.0 { 0.0 } else { lo / hi + 1e-9 }
}

/// A location's identity for pair bookkeeping.
type LocKey<'f> = (&'f str, usize, &'f str);

fn lockey(l: &Location) -> LocKey<'_> {
    (&l.file, l.line, &l.unit)
}

/// Every unordered pair of sites the clone passes reported together, in both orders so
/// membership is one lookup. A pair the structural passes claimed is their finding.
fn clone_pairs<'f>(
    findings: impl IntoIterator<Item = &'f Finding>,
) -> HashSet<(LocKey<'f>, LocKey<'f>)> {
    let mut pairs = HashSet::new();
    for f in findings {
        for (x, a) in f.locations.iter().enumerate() {
            for b in &f.locations[x + 1..] {
                pairs.insert((lockey(a), lockey(b)));
                pairs.insert((lockey(b), lockey(a)));
            }
        }
    }
    pairs
}

/// Reimplementation candidates across `files`, never across languages: one
/// `:reimplementation` flag at the `High` band per pair of functions whose IDF-weighted
/// vocabulary overlap reaches `threshold`, its value the overlap as a percent.
///
/// A pair is skipped when the smaller is under [`REIMPL_SIZE_RATIO`] of the larger, when the
/// digests match (an exact clone), when the names match (overloads and interface methods
/// share vocabulary legitimately), when either calls the other by name (a caller shares its
/// callee's vocabulary, and a reimplementation does not call the original), or when
/// `clone_findings` already reports the pair. Suppressed when either member carries a
/// `deadhead-ignore: reimplementation` directive. Highest overlap first, then by sites.
pub fn cluster_reimplementations<'f>(
    files: &[FileDigest],
    min_size: usize,
    threshold: f64,
    clone_findings: impl IntoIterator<Item = &'f Finding>,
) -> Vec<Finding> {
    let units = reimpl_units(files, min_size);
    let cloned = clone_pairs(clone_findings);
    let mut by_language: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, u) in units.iter().enumerate() {
        by_language.entry(u.language).or_default().push(i);
    }
    let mut findings = Vec::new();
    for members in by_language.values().filter(|m| m.len() >= 2) {
        let vocabulary = Vocabulary::new(members.iter().map(|&i| &units[i].terms));
        let mass = vocabulary.masses();
        findings.extend(candidate_pairs(
            vocabulary.units(),
            &vocabulary.rare,
            |x, y| {
                let (a, b) = (&units[members[x]], &units[members[y]]);
                if same_work(a, b) || score_bound(mass[x], mass[y]) < threshold {
                    return None;
                }
                let score =
                    reimpl_score(&vocabulary.units[x], &vocabulary.units[y], &vocabulary.idf);
                let reported = score >= threshold
                    && !cloned.contains(&(lockey(&a.location), lockey(&b.location)));
                reported.then(|| pair_finding(a, b, score))
            },
        ));
    }
    findings.sort_by(|f, g| {
        let key = |f: &Finding| {
            let (first, last) = (&f.locations[0], &f.locations[1]);
            (
                std::cmp::Reverse(f.value),
                (first.file.clone(), first.line),
                (last.file.clone(), last.line),
            )
        };
        key(f).cmp(&key(g))
    });
    findings
}

/// Per term, the units holding it in ascending order, for each term `rare` marks; empty for
/// the rest.
fn rare_postings(units: &[Vec<u32>], rare: &[bool]) -> Vec<Vec<usize>> {
    let mut posting: Vec<Vec<usize>> = vec![Vec::new(); rare.len()];
    for (i, terms) in units.iter().enumerate() {
        for &t in terms.iter().filter(|&&t| rare[t as usize]) {
            posting[t as usize].push(i);
        }
    }
    posting
}

/// Whether a pair is explained without a reimplementation: a fragment against a whole, an
/// exact clone, one name, or one calling the other.
fn same_work(a: &ReimplUnit<'_>, b: &ReimplUnit<'_>) -> bool {
    as_f64(a.size.min(b.size)) < REIMPL_SIZE_RATIO * as_f64(a.size.max(b.size))
        || a.digest == b.digest
        || a.name == b.name
        || calls_either(a, b)
}

fn calls_either(a: &ReimplUnit<'_>, b: &ReimplUnit<'_>) -> bool {
    a.callees.contains(b.name) || b.callees.contains(a.name)
}

fn pair_finding(a: &ReimplUnit<'_>, b: &ReimplUnit<'_>, score: f64) -> Finding {
    let mut locations = vec![a.location.clone(), b.location.clone()];
    locations.sort_by(|l, m| (&l.file, l.line).cmp(&(&m.file, m.line)));
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a score in [0, 1] rounds to a percent"
    )]
    let percent = (100.0 * score).round_ties_even() as i64;
    Finding {
        metric: relational::REIMPLEMENTATION.to_owned(),
        kind: FindingKind::Flag,
        value: Some(percent),
        absolute: Band::High,
        percentile: None,
        suppressed: a.suppressed || b.suppressed,
        locations,
        distance: None,
    }
}

/// The `:reimplementation` pass, off unless `[rules]` turns it on. It reads the clone
/// passes' findings before any diff scoping: a pair is excluded because the structural
/// passes reported it at all, not because the diff kept it.
pub struct Reimplementations;

impl CorpusPass for Reimplementations {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        if !cx.config.rule_enabled(relational::REIMPLEMENTATION, false) {
            return Vec::new();
        }
        let clones = cx.exact_clones().chain(cx.near_clones());
        let mut findings = cluster_reimplementations(
            cx.files,
            cx.config.clones().min_size,
            cx.config.reimpl_threshold(),
            clones,
        );
        if !findings.is_empty() {
            rank_clones(&mut findings, cx.module_placement());
        }
        findings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_bound_never_falls_below_the_score() {
        let words = ["ab", "cd", "ef", "gh", "ij", "kl", "mn"];
        let sets: Vec<BTreeSet<String>> = (1u32..64)
            .map(|mask| {
                (0..words.len())
                    .filter(|&i| mask & (1 << i) != 0)
                    .map(|i| words[i].to_owned())
                    .collect()
            })
            .collect();
        let v = Vocabulary::new(&sets);
        let mass = v.masses();
        for x in 0..sets.len() {
            for y in 0..sets.len() {
                let score = reimpl_score(&v.units[x], &v.units[y], &v.idf);
                assert!(score_bound(mass[x], mass[y]) >= score, "{x} {y}");
            }
        }
    }
}
