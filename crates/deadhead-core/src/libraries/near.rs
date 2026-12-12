//! Library code a project implements approximately: the copy-paste-then-edit the exact
//! join cannot see, since one added guard clause changes the shape and the hash with it.

use std::collections::{BTreeMap, HashSet};

use rayon::prelude::*;

use super::finding::{
    LibraryRule, RefMatch, coverage_percent, library_finding, sort_library_findings,
};
use super::{LibraryGrain, LibraryScan, RefAnchor, library_grain, library_pass_runs};
use crate::clones::{
    BandedSide, Histogram, anchor_floor, capped_length, clone_units, cross_candidates,
    histogram_of, lcs_length, multiset_overlap, ratio, sorted_prefix, subtree_nodes, type_overlap,
    unit_subtrees,
};
use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::report::{Finding, Location};
use crate::rules::relational;
use crate::suppress::is_suppressed;

/// The default cutoff for a cross-corpus near-miss, `|LCS|` over the shorter side, the
/// default of `[clones] library_threshold`. Higher than the within-corpus cutoff, and
/// measured rather than inherited: over ten Julia projects in Dendro.jl the population
/// decays smoothly from 0.85 to 0.98 with no gap to sit in, and 0.90 is the last cutoff
/// that kept the true positives the sample turned up.
pub const DEFAULT_LIBRARY_THRESHOLD: f64 = 0.9;

/// The search bands one query band reaches across corpora. A cross-corpus query is
/// directional, with no reverse query to cover a pair straddling a boundary from the other
/// side, so it reaches the band below as well as the band above.
pub const CROSS_BANDS: [i32; 3] = [-1, 0, 1];

/// One region of the project the near pass compares: where to report it, its near-miss
/// features, its exact `digest`, whether it is a `whole` function, and the size and first
/// line of the unit enclosing it. `unit_size` is the coverage denominator and stays the
/// whole unit even for a block, because the score answers how much of this function of
/// mine a library holds. `unit_line` identifies that unit: a name does not, since Julia
/// puts several methods of one name in one file.
struct ProjectRegion<'a> {
    language: &'a str,
    location: Location,
    suppressed: bool,
    sequence: Vec<u64>,
    sorted: Vec<u64>,
    histogram: Histogram<'a>,
    digest: u64,
    whole: bool,
    unit_size: usize,
    unit_line: usize,
}

impl ProjectRegion<'_> {
    /// The unit enclosing the region, by file and first line.
    fn unit(&self) -> (&str, usize) {
        (self.location.file.as_str(), self.unit_line)
    }

    fn features(&self) -> NearFeatures<'_, '_> {
        NearFeatures {
            sequence: &self.sequence,
            sorted: &self.sorted,
            histogram: &self.histogram,
        }
    }
}

/// The regions the near pass compares: at the `Unit` grain the whole units the
/// within-corpus pass reads, at `Anchor` every anchor, so a library function's shape
/// appearing edited inside a much larger project function is proposed. A block and the
/// function holding it land in different size bands, which the unit grain cannot cross.
fn project_regions(
    files: &[FileDigest],
    min_size: usize,
    grain: LibraryGrain,
) -> Vec<ProjectRegion<'_>> {
    let metric = relational::LIBRARY_NEAR_DUPLICATE;
    if grain == LibraryGrain::Unit {
        return clone_units(files, min_size, metric)
            .into_iter()
            .map(|u| ProjectRegion {
                language: u.language,
                unit_line: u.location.line,
                location: u.location,
                suppressed: u.suppressed,
                sequence: u.sequence,
                sorted: u.sorted,
                histogram: u.histogram,
                digest: u.digest,
                whole: true,
                unit_size: u.size,
            })
            .collect();
    }
    files
        .par_iter()
        .map(|f| file_anchor_regions(f, min_size))
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .collect()
}

fn file_anchor_regions(f: &FileDigest, min_size: usize) -> Vec<ProjectRegion<'_>> {
    let view = f.view();
    let path = f.path().to_string_lossy();
    let directives = &f.suppressions().directives;
    let hashes = f.subtrees();
    let metric = relational::LIBRARY_NEAR_DUPLICATE;
    let mut out = Vec::new();
    for unit in view.units() {
        let st = unit_subtrees(&view, unit);
        let name = view.unit_name(unit);
        for &node in &st {
            if anchor_floor(&view, node, min_size).is_none_or(|floor| hashes.size(node) < floor) {
                continue;
            }
            let whole = view.index.is_function(node);
            let sub = if whole {
                st.clone()
            } else {
                subtree_nodes(&view, &[node])
            };
            let sequence: Vec<u64> = sub.iter().map(|&n| hashes.hash(n)).collect();
            let line = view.flat.start_point(node).row + 1;
            out.push(ProjectRegion {
                language: f.language(),
                location: Location::new(path.as_ref(), line, name),
                suppressed: is_suppressed(directives, line, metric),
                sorted: sorted_prefix(&sequence),
                sequence,
                histogram: histogram_of(f.tree(), &sub),
                digest: hashes.hash(node),
                whole,
                unit_size: st.len(),
                unit_line: unit.firstline(),
            });
        }
    }
    out
}

/// The `:library_near_duplicate` pass, on by default and inert with no library configured.
pub struct LibraryNearDuplicates;

impl CorpusPass for LibraryNearDuplicates {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        if !library_pass_runs(cx, relational::LIBRARY_NEAR_DUPLICATE) {
            return Vec::new();
        }
        let kept = |l: &Location| cx.in_scope_at(l);
        let scan = LibraryScan {
            references: cx.references,
            clones: cx.config.clones(),
            kept: &kept,
        };
        let exact_runs = library_pass_runs(cx, relational::LIBRARY_DUPLICATE);
        cluster_library_near_duplicates(cx.files, &scan, exact_runs)
    }
}

/// Project code a library implements approximately, one `:library_near_duplicate` per
/// project region, never across languages. The library side is indexed and the project's
/// queried against it, size-banded as [`cross_candidates`] proposes and confirmed by an
/// LCS read against the shorter side, so a library function almost wholly inside one of
/// yours counts as much as the other way round, at `scan.clones`' library threshold and
/// radius. The value is coverage of the project's enclosing unit. While `exact_runs`, the
/// `:library_duplicate` pass reporting, an exact match is left to it, and so is a region a
/// library holds exactly and every region of a unit a library holds exactly, unless that
/// unit's site fails `scan.kept`, the diff scope. At the `Anchor` grain a region inside a
/// unit that matched whole is dropped, the larger region being the finding, unless that
/// unit's site fails `scan.kept`, when the region reports in its place.
///
/// Every finding reports at `Warn`, so this pass never reaches the gate. That is measured:
/// in Dendro.jl over ten Julia projects, precision on its would-be gate findings was a
/// third of the exact pass's, and a higher cutoff discards the true positives before the
/// coincidences. The weaker match test against thousands of library units is why.
pub fn cluster_library_near_duplicates(
    files: &[FileDigest],
    scan: &LibraryScan<'_>,
    exact_runs: bool,
) -> Vec<Finding> {
    let regions = project_regions(files, scan.clones.min_size, library_grain(scan.clones));
    let matches = scan.near_matches(&regions, !exact_runs);
    // A region below a unit that matched whole names no separate edit. Approximate matching
    // is not monotone as exact matching is, so this is a reporting choice, not soundness.
    let covered: HashSet<(&str, usize)> = matches
        .keys()
        .map(|&i| &regions[i])
        .filter(|r| r.whole && (scan.kept)(&r.location))
        .map(ProjectRegion::unit)
        .collect();
    // A region a library holds exactly is `:library_duplicate`'s, which already names the
    // code to import; a similar library function besides is a second import to weigh. So is
    // every region of a unit held whole while the scope keeps that unit's exact finding; once
    // it does not, the exact pass reports the held regions inside and the rest report here.
    // With the exact pass off nothing names them, so they report here.
    let held = |r: &ProjectRegion<'_>| exact_runs && scan.holds_exactly(r);
    let exact: HashSet<(&str, usize)> = regions
        .iter()
        .filter(|r| r.whole && (scan.kept)(&r.location) && held(r))
        .map(ProjectRegion::unit)
        .collect();
    let mut findings: Vec<Finding> = matches
        .into_iter()
        .filter(|&(i, _)| {
            let r = &regions[i];
            let unit = r.unit();
            !exact.contains(&unit) && (r.whole || !covered.contains(&unit)) && !held(r)
        })
        .map(|(i, found)| {
            let r = &regions[i];
            let rule = LibraryRule::NearDuplicate;
            library_finding(rule, r.location.clone(), found, r.suppressed)
        })
        .collect();
    sort_library_findings(&mut findings);
    findings
}

impl<'a> LibraryScan<'a> {
    /// Each region's library evidence, over the library anchors of its language.
    fn near_matches(
        &self,
        regions: &[ProjectRegion<'_>],
        admit_exact: bool,
    ) -> BTreeMap<usize, Vec<RefMatch<'a>>> {
        let mut pools: BTreeMap<&str, Vec<(&str, &RefAnchor)>> = BTreeMap::new();
        for r in self.references {
            for a in r.near_candidates() {
                pools
                    .entry(a.language.as_str())
                    .or_default()
                    .push((r.library(), a));
            }
        }
        let mut by_language: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, r) in regions.iter().enumerate() {
            by_language.entry(r.language).or_default().push(i);
        }
        let query = NearQuery {
            regions,
            threshold: self.clones.library_threshold,
            radius_factor: self.clones.radius_factor,
            admit_exact,
        };
        let mut matches = BTreeMap::new();
        for (language, idxs) in &by_language {
            if let Some(pool) = pools.get(language) {
                query.library_pairs(&mut matches, idxs, pool);
            }
        }
        matches
    }

    /// Whether a library holds `r` exactly.
    fn holds_exactly(&self, r: &ProjectRegion<'_>) -> bool {
        self.references
            .iter()
            .any(|lib| !lib.matching(r.language, r.digest).is_empty())
    }
}

/// Each `pool` anchor's node-type histogram and sorted hash prefix, in pool order.
fn pool_features<'r>(pool: &[(&str, &'r RefAnchor)]) -> (Vec<Histogram<'r>>, Vec<Vec<u64>>) {
    let histograms = pool
        .iter()
        .map(|(_, a)| a.histogram.iter().map(|(t, c)| (t.as_str(), *c)).collect())
        .collect();
    let sorted = pool
        .iter()
        .map(|(_, a)| sorted_prefix(&a.sequence))
        .collect();
    (histograms, sorted)
}

/// The project regions the near search queries, and the verdict it confirms them by.
struct NearQuery<'q, 'a> {
    regions: &'q [ProjectRegion<'a>],
    threshold: f64,
    radius_factor: f64,
    admit_exact: bool,
}

/// What the cross-corpus verdict reads of one side of a pair.
struct NearFeatures<'f, 'a> {
    sequence: &'f [u64],
    sorted: &'f [u64],
    histogram: &'f Histogram<'a>,
}

/// `|LCS|` of two sides when it reaches `threshold` of the shorter side's capped length,
/// where the within-corpus test reads the longer: a library function almost wholly inside
/// one of yours is still a re-implementation. The bounds and the verdict divide by that one
/// denominator, so neither can be retuned without the other, and [`cross_candidates`]
/// proposes pairs by the multiset bound read against it.
fn shorter_side_lcs(
    ours: &NearFeatures<'_, '_>,
    theirs: &NearFeatures<'_, '_>,
    threshold: f64,
) -> Option<usize> {
    let denom = capped_length(ours.sequence).min(capped_length(theirs.sequence));
    if denom == 0
        || ratio(
            type_overlap(ours.histogram, theirs.histogram).min(denom),
            denom,
        ) < threshold
        || ratio(multiset_overlap(ours.sorted, theirs.sorted), denom) < threshold
    {
        return None;
    }
    let lcs = lcs_length(ours.sequence, theirs.sequence);
    (ratio(lcs, denom) >= threshold).then_some(lcs)
}

impl NearQuery<'_, '_> {
    /// Confirms one language's proposed pairs, the regions `idxs` against `pool`, by
    /// [`shorter_side_lcs`], and records each region's evidence. A library anchor identical
    /// to the region is a candidate only when `admit_exact`, as it is while no exact pass
    /// reports it.
    fn library_pairs<'r>(
        &self,
        matches: &mut BTreeMap<usize, Vec<RefMatch<'r>>>,
        idxs: &[usize],
        pool: &[(&'r str, &'r RefAnchor)],
    ) {
        let regions = self.regions;
        let (histograms, sorted) = pool_features(pool);
        let query = BandedSide {
            histograms: idxs.iter().map(|&i| &regions[i].histogram).collect(),
            sizes: idxs.iter().map(|&i| regions[i].sequence.len()).collect(),
            sorted: idxs.iter().map(|&i| regions[i].sorted.as_slice()).collect(),
        };
        let search = BandedSide {
            histograms: histograms.iter().collect(),
            sizes: pool.iter().map(|(_, a)| a.size).collect(),
            sorted: sorted.iter().map(Vec::as_slice).collect(),
        };
        let admit =
            |q: usize, p: usize| self.admit_exact || regions[idxs[q]].digest != pool[p].1.hash;
        let keep = |q: usize, p: usize| {
            let theirs = NearFeatures {
                sequence: &pool[p].1.sequence,
                sorted: &sorted[p],
                histogram: &histograms[p],
            };
            shorter_side_lcs(&regions[idxs[q]].features(), &theirs, self.threshold)
                .map(|lcs| (q, p, lcs))
        };
        let (threshold, radius) = (self.threshold, self.radius_factor);
        let hits = cross_candidates(
            &query,
            &search,
            threshold,
            radius,
            &CROSS_BANDS,
            admit,
            keep,
        );
        for (q, p, lcs) in hits {
            let (library, anchor) = pool[p];
            matches.entry(idxs[q]).or_default().push(RefMatch {
                library,
                anchor,
                coverage: coverage_percent(lcs, regions[idxs[q]].unit_size),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clones::test_corpus::{Rng, fixture_files, generated, unit};
    use crate::clones::{CloneUnit, banded_candidates};

    fn features<'u, 'a>(u: &'u CloneUnit<'a>) -> NearFeatures<'u, 'a> {
        NearFeatures {
            sequence: &u.sequence,
            sorted: &u.sorted,
            histogram: &u.histogram,
        }
    }

    fn side<'u, 'a>(units: &'u [CloneUnit<'a>]) -> BandedSide<'u, 'a> {
        BandedSide {
            histograms: units.iter().map(|u| &u.histogram).collect(),
            sizes: units.iter().map(|u| u.size).collect(),
            sorted: units.iter().map(|u| u.sorted.as_slice()).collect(),
        }
    }

    /// The pairs `(project, library, |LCS|)` the library verdict confirms, proposed by the
    /// prefix-filter index, or by the band scan alone with `scan`.
    fn hits(
        project: &[CloneUnit<'_>],
        library: &[CloneUnit<'_>],
        (threshold, radius_factor): (f64, f64),
        scan: bool,
    ) -> Vec<(usize, usize, usize)> {
        let (query, search) = (side(project), side(library));
        let admit = |q: usize, p: usize| project[q].digest != library[p].digest;
        let keep = |q: usize, p: usize| {
            shorter_side_lcs(&features(&project[q]), &features(&library[p]), threshold)
                .map(|lcs| (q, p, lcs))
        };
        if scan {
            banded_candidates(&query, &search, radius_factor, &CROSS_BANDS, admit, keep)
        } else {
            cross_candidates(
                &query,
                &search,
                threshold,
                radius_factor,
                &CROSS_BANDS,
                admit,
                keep,
            )
        }
    }

    /// Asserts the index finds the pairs the band scan finds, at each `(threshold,
    /// radius_factor)`.
    fn assert_same_hits(
        project: &[CloneUnit<'_>],
        library: &[CloneUnit<'_>],
        settings: &[(f64, f64)],
    ) {
        for &s in settings {
            let indexed = hits(project, library, s, false);
            assert_eq!(indexed, hits(project, library, s, true), "{s:?}");
        }
    }

    /// `base` with up to `edits` substitutions and deletions, then `grow` random hashes
    /// inserted.
    fn edited(rng: &mut Rng, base: &[u64], edits: usize, grow: usize) -> Vec<u64> {
        let mut copy = base.to_vec();
        for _ in 0..rng.below(1 + edits) {
            let at = rng.below(copy.len());
            if rng.below(2) == 0 {
                copy[at] = rng.below(24) as u64;
            } else if copy.len() > 2 {
                copy.remove(at);
            }
        }
        for _ in 0..grow {
            let at = rng.below(copy.len() + 1);
            copy.insert(at, rng.below(24) as u64);
        }
        copy
    }

    /// Project and library functions where one side holds the other nearly whole: a lightly
    /// edited copy on one side, the same code grown by a fifth to nine tenths on the other, so
    /// `|LCS|` over the longer side falls short where over the shorter it clears. Which corpus
    /// holds the longer copy alternates, and lengths cross band edges and [`LCS_CAP`].
    ///
    /// [`LCS_CAP`]: crate::clones::LCS_CAP
    fn nested() -> (Vec<CloneUnit<'static>>, Vec<CloneUnit<'static>>) {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let (mut project, mut library) = (Vec::new(), Vec::new());
        for family in 0..80 {
            let len = [
                8, 12, 15, 16, 24, 31, 33, 48, 63, 64, 100, 127, 130, 200, 255, 300, 390, 410,
            ][rng.below(18)];
            let base: Vec<u64> = (0..len).map(|_| rng.below(24) as u64).collect();
            let short = edited(&mut rng, &base, len / 16, 0);
            let grow = len * (2 + rng.below(8)) / 10;
            let long = edited(&mut rng, &base, len / 16, grow);
            let (ours, theirs) = if family % 2 == 0 {
                (long, short)
            } else {
                (short, long)
            };
            project.push(unit(project.len(), ours));
            library.push(unit(library.len(), theirs));
        }
        for (i, u) in generated().into_iter().enumerate() {
            if i % 2 == 0 {
                project.push(u);
            } else {
                library.push(u);
            }
        }
        (project, library)
    }

    #[test]
    fn the_cross_index_finds_the_pairs_the_band_scan_finds_on_a_generated_corpus() {
        let (project, library) = nested();
        let settings = [(0.9, 0.5), (0.9, 2.0), (0.75, 0.5), (1.0, 0.5)];
        assert_same_hits(&project, &library, &settings);
        // A low cutoff measures nearly every pair, so it reads the small units alone.
        let small = |units: &[CloneUnit<'static>]| -> Vec<CloneUnit<'static>> {
            units.iter().filter(|u| u.size < 70).cloned().collect()
        };
        assert_same_hits(
            &small(&project),
            &small(&library),
            &[(0.5, 0.5), (0.0, 0.5)],
        );
    }

    #[test]
    fn the_generated_corpus_confirms_pairs_only_the_shorter_side_clears() {
        let (project, library) = nested();
        let found = hits(&project, &library, (0.9, 2.0), false);
        // Pairs the longer-side test would refuse, by which corpus holds the longer side.
        let (mut ours_longer, mut theirs_longer) = (0, 0);
        for &(q, p, lcs) in &found {
            let (ours, theirs) = (
                capped_length(&project[q].sequence),
                capped_length(&library[p].sequence),
            );
            if ratio(lcs, ours.max(theirs)) < 0.9 {
                if ours > theirs {
                    ours_longer += 1;
                } else {
                    theirs_longer += 1;
                }
            }
        }
        assert!(ours_longer >= 10, "{ours_longer} of {}", found.len());
        assert!(theirs_longer >= 10, "{theirs_longer} of {}", found.len());
    }

    #[test]
    fn the_cross_index_finds_the_pairs_the_band_scan_finds_on_the_fixtures() {
        for (language, extension) in [("julia", "jl"), ("python", "py")] {
            let files = fixture_files(language, extension);
            for min_size in [3, 10] {
                let units = clone_units(&files, min_size, relational::LIBRARY_NEAR_DUPLICATE);
                assert!(units.len() > 10, "{language}: {}", units.len());
                assert_same_hits(&units, &units, &[(0.9, 0.5), (0.6, 0.5)]);
            }
        }
    }
}
