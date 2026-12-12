//! `:low_cohesion` over inline sources. Ports Dendro.jl's `test/cohesion.jl`. Which
//! bindings link a file's units, language by language, is tested on `binding_groups` itself,
//! in `graph_edges.rs` here and in deadhead-core.

use crate::support::digests;

use deadhead_core::{
    Band, COHESION_UBIQUITY, CohesionFloor, Config, Finding, FindingKind, IgnoreSet,
    MIN_COHESION_FILES, Reading, build_corpus_graph_within, cluster_low_cohesion, corpus_symbols,
    resolve_linkage, test_files,
};
use digests::digest;

/// No size floor, so a few one-line functions make a file to read.
const NO_FLOOR: CohesionFloor = CohesionFloor {
    min_units: 0,
    min_lines: 0,
};

/// `:low_cohesion` over one file under `band` and `floor`, its graph's within-file links
/// dropping any binding more than `ubiquity` of the file's units reference.
fn low_cohesion_with(
    lang: &str,
    path: &str,
    src: &str,
    ubiquity: f64,
    band: (usize, usize),
    floor: &CohesionFloor,
) -> Vec<Finding> {
    let files = digest(&[(lang, path, src)]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    let graph = build_corpus_graph_within(&files, &table, &linkage, ubiquity);
    let reading = Reading {
        band,
        cut: 0.95,
        min_files: MIN_COHESION_FILES,
    };
    let tests = test_files(
        files.iter().map(|f| (f.language(), f.path())),
        &[],
        &IgnoreSet::default(),
    );
    cluster_low_cohesion(
        &files,
        &tests,
        &graph,
        &graph.adjacency(true),
        &reading,
        floor,
    )
    .findings
}

/// `:low_cohesion` over one file under the band `(2, 3)` and no size floor.
fn low_cohesion_at(lang: &str, path: &str, src: &str, ubiquity: f64) -> Vec<Finding> {
    low_cohesion_with(lang, path, src, ubiquity, (2, 3), &NO_FLOOR)
}

fn low_cohesion(lang: &str, path: &str, src: &str) -> Vec<Finding> {
    low_cohesion_at(lang, path, src, COHESION_UBIQUITY)
}

/// Whether a one-file Julia corpus holds a single concern.
fn cohesive(src: &str) -> bool {
    low_cohesion("julia", "c.jl", src).is_empty()
}

fn sites(f: &Finding) -> Vec<(&str, usize)> {
    f.locations
        .iter()
        .map(|l| (l.unit.as_str(), l.line))
        .collect()
}

// Two groups, each sharing a helper, with no binding between them: two components.
#[test]
fn low_cohesion_flags_a_file_split_into_independent_concerns() {
    let src = "ha(x) = x + 1\na1(p) = ha(p)\na2(p) = ha(p) + 1\nhb(y) = y * 2\nb1(q) = hb(q)\nb2(q) = hb(q) + 1\n";
    let found = low_cohesion("julia", "c.jl", src);
    assert_eq!(found.len(), 1);
    let hit = &found[0];
    assert_eq!(hit.metric, "low_cohesion");
    assert_eq!(hit.kind, FindingKind::Scalar);
    assert_eq!(hit.value, Some(2));
    assert_eq!(hit.absolute, Band::Warn);
    // One representative per component, ordered by line: each group's helper.
    assert_eq!(sites(hit), [("ha", 1), ("hb", 4)]);
}

// A test file is a set of independent tests by design, so it is not scored: the same split
// file under Julia's `test/` reports nothing.
#[test]
fn low_cohesion_never_scores_a_test_file() {
    let src = "ha(x) = x + 1\na1(p) = ha(p)\na2(p) = ha(p) + 1\nhb(y) = y * 2\nb1(q) = hb(q)\nb2(q) = hb(q) + 1\n";
    assert_eq!(low_cohesion("julia", "src/c.jl", src).len(), 1);
    assert_eq!(low_cohesion("julia", "test/c.jl", src).len(), 0);
}

// A test file leaves the percentile baseline too, so a source file ranks against source
// files: of three split files, only the one under `src/` is a reading.
#[test]
fn low_cohesion_ranks_a_source_file_without_test_files() {
    let split = "ha(x) = x + 1\na1(p) = ha(p)\nhb(y) = y * 2\nb1(q) = hb(q)\n";
    let files = digest(&[
        ("julia", "src/a.jl", split),
        ("julia", "test/b.jl", split),
        ("julia", "test/c.jl", split),
    ]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    let graph = build_corpus_graph_within(&files, &table, &linkage, COHESION_UBIQUITY);
    let tests = test_files(
        files.iter().map(|f| (f.language(), f.path())),
        &[],
        &IgnoreSet::default(),
    );
    let reading = Reading {
        band: (2, 3),
        cut: 0.95,
        min_files: MIN_COHESION_FILES,
    };
    let ranked = cluster_low_cohesion(
        &files,
        &tests,
        &graph,
        &graph.adjacency(true),
        &reading,
        &NO_FLOOR,
    );
    assert_eq!(ranked.findings.len(), 1);
    assert_eq!(ranked.withheld.map(|w| w.readings), Some(1));
}

// Every function reaches the one helper, directly or through another: one component.
#[test]
fn low_cohesion_passes_a_cohesive_file() {
    assert!(cohesive(
        "h(x) = x + 1\nf1(p) = h(p)\nf2(p) = h(p) + h(p)\nf3(p) = h(f1(p))\n"
    ));
}

// Two concerns, but every function also reads `FOO`. Keeping that edge folds them into one
// component; dropping `FOO` as cross-cutting restores the two concerns.
#[test]
fn low_cohesion_ubiquity_drop_separates_concerns_sharing_a_utility() {
    let src = "const FOO = 1\nha(x) = x + FOO\na1(p) = ha(p) + FOO\nhb(y) = y + FOO\nb1(q) = hb(q) + FOO\n";
    assert_eq!(
        low_cohesion_at("julia", "c.jl", src, 1.0),
        [] as [deadhead_core::Finding; 0]
    );
    let dropped = low_cohesion_at("julia", "c.jl", src, 0.5);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].value, Some(2));
}

#[test]
fn low_cohesion_respects_deadhead_ignore_file() {
    let src = "# deadhead-ignore-file: low_cohesion\nha(x) = x + 1\na1(p) = ha(p)\nhb(y) = y * 2\nb1(q) = hb(q)\n";
    let found = low_cohesion("julia", "c.jl", src);
    assert_eq!(found.len(), 1);
    assert!(found[0].suppressed);
}

// Scattering is about external pull, cohesion about internal: three independent functions
// are three components here and no scattering (see `scattered.rs`).
#[test]
fn low_cohesion_flags_a_bag_of_independent_functions() {
    assert_ne!(
        low_cohesion("julia", "c.jl", "p() = 1\nq() = 2\nr() = 3\n"),
        [] as [deadhead_core::Finding; 0]
    );
}

/// A `src/util.ts` of four unrelated helpers in 24 lines.
const UTIL_TS: &str = "export function parsePort(text: string): number {
  const value = Number(text);
  if (Number.isNaN(value)) {
    throw new Error(`bad port: ${text}`);
  }
  return value;
}

export function tryParseJson(text: string): unknown {
  try {
    return JSON.parse(text);
  // deadhead-ignore: empty_catch
  } catch (e) {
  }
  return undefined;
}

export function scale(x: number, factor: number, offset: number): number {
  return x * factor + offset;
}

export function clamp(x: number, lo: number, hi: number): number {
  return Math.min(Math.max(x, lo), hi);
}
";

/// The default bands and floor, as a scan with no config reads them.
fn low_cohesion_by_default(path: &str, src: &str) -> Vec<Finding> {
    let config = Config::default();
    low_cohesion_with(
        "typescript",
        path,
        src,
        COHESION_UBIQUITY,
        config.relational().low_cohesion,
        config.cohesion_floor(),
    )
}

// Four helpers in 24 lines are a small helper file, not four concerns to split apart.
#[test]
fn low_cohesion_skips_a_small_helper_file() {
    assert_eq!(UTIL_TS.lines().count(), 24);
    assert_eq!(
        low_cohesion_by_default("src/util.ts", UTIL_TS),
        [] as [deadhead_core::Finding; 0]
    );
    // The floor is all that withholds it: without one it reads four groups.
    let unfloored = low_cohesion_with(
        "typescript",
        "src/util.ts",
        UTIL_TS,
        COHESION_UBIQUITY,
        (4, 6),
        &NO_FLOOR,
    );
    assert_eq!(unfloored.len(), 1);
    assert_eq!(unfloored[0].value, Some(4));
}

// The same helpers grown past both floors, six unrelated functions over 48 lines, still read
// as six concerns.
#[test]
fn low_cohesion_flags_an_unrelated_file_past_the_floor() {
    let extra = "
export function words(text: string): string[] {
  const parts = text.split(/\\s+/);
  const kept = parts.filter((p) => p.length > 0);
  return kept;
}

export function mean(xs: number[]): number {
  let total = 0;
  for (const x of xs) {
    total += x;
  }
  return xs.length === 0 ? 0 : total / xs.length;
}

export function retryDelay(attempt: number): number {
  const base = 100 * 2 ** attempt;
  return Math.min(base, 10_000);
}
";
    let src = format!("{UTIL_TS}{extra}");
    assert!(src.lines().count() >= 40, "{}", src.lines().count());
    let found = low_cohesion_by_default("src/util.ts", &src);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].value, Some(7));
    assert_eq!(found[0].absolute, Band::High);
}

// Each floor withholds a file on its own: enough units in too few lines, or enough lines
// across too few units.
#[test]
fn low_cohesion_floor_reads_units_and_lines_apart() {
    let bag = "p1() = 1\np2() = 2\np3() = 3\np4() = 4\np5() = 5\n";
    let units_only = CohesionFloor {
        min_units: 5,
        min_lines: 0,
    };
    let lines_only = CohesionFloor {
        min_units: 0,
        min_lines: 6,
    };
    let five_units = CohesionFloor {
        min_units: 6,
        min_lines: 0,
    };
    let at = |floor: &CohesionFloor| low_cohesion_with("julia", "c.jl", bag, 1.0, (2, 3), floor);
    assert_eq!(at(&units_only).len(), 1);
    assert_eq!(at(&lines_only), [] as [deadhead_core::Finding; 0]);
    assert_eq!(at(&five_units), [] as [deadhead_core::Finding; 0]);
}
