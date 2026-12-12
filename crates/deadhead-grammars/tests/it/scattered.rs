//! `:scattered` over inline corpora. Ports Dendro.jl's `test/scattered.jl`.

use crate::support::digests;

use deadhead_core::{
    Band, Finding, FindingKind, IgnoreSet, MIN_SCATTERED_FILES, Partition, Reading,
    build_corpus_graph, cluster_scattered, communities, corpus_symbols, resolve_linkage,
    test_files,
};
use deadhead_lua::LuaHost;
use digests::digest;

fn scattered(spec: &[(&str, &str, &str)]) -> Vec<Finding> {
    let files = digest(spec);
    let table = corpus_symbols(&files);
    let graph = build_corpus_graph(&files, &table, &resolve_linkage(&files, &table));
    let reading = Reading {
        band: (2, 3),
        cut: 0.95,
        min_files: MIN_SCATTERED_FILES,
    };
    let comm = communities(&graph.adjacency(true));
    let tests = test_files(
        files.iter().map(|f| (f.language(), f.path())),
        &[],
        &IgnoreSet::default(),
    );
    let part = Partition {
        files: &files,
        tests: &tests,
        graph: &graph,
        comm: &comm,
    };
    cluster_scattered(&part, &reading).findings
}

const MOD: (&str, &str, &str) = (
    "julia",
    "mod.jl",
    "include(\"foo.jl\")\ninclude(\"a.jl\")\ninclude(\"b.jl\")\n",
);
const FOO: (&str, &str, &str) = (
    "julia",
    "foo.jl",
    "fa() = ay() + az()\nfb() = by() + bz()\n",
);
const A: (&str, &str, &str) = ("julia", "a.jl", "ay() = az()\naz() = ay()\n");
const B: (&str, &str, &str) = ("julia", "b.jl", "by() = bz()\nbz() = by()\n");

// foo.jl's two units share no binding: `fa` couples only to a.jl, `fb` only to b.jl. Each
// is drawn into a different other file's community, so foo.jl is scattered.
#[test]
fn scattered_flags_a_file_whose_units_are_pulled_into_different_files() {
    let findings = scattered(&[MOD, FOO, A, B]);
    assert_eq!(findings.len(), 1, "{findings:?}");
    let f = &findings[0];
    assert_eq!(f.metric, "scattered");
    assert_eq!(f.kind, FindingKind::Scalar);
    assert_eq!(f.value, Some(2));
    assert_eq!(f.absolute, Band::Warn);
    // Four files, so the percentile gate stays off: only the absolute band fires.
    assert_eq!(f.percentile, None);
    // One representative per elsewhere-anchored community, ordered by line.
    let sites: Vec<_> = f
        .locations
        .iter()
        .map(|l| (l.unit.as_str(), l.line))
        .collect();
    assert_eq!(sites, [("fa", 1), ("fb", 2)]);
}

// foo.jl's units share the file-local helper `h`, so the within-file edges hold them in one
// community despite `fa`'s single call out to a.jl.
#[test]
fn scattered_leaves_a_cohesive_file_alone() {
    let m = (
        "julia",
        "mod.jl",
        "include(\"foo.jl\")\ninclude(\"a.jl\")\n",
    );
    let foo = (
        "julia",
        "foo.jl",
        "h() = 1\nfa() = h() + ay()\nfb() = h() + fa()\n",
    );
    assert_eq!(scattered(&[m, foo, A]), [] as [deadhead_core::Finding; 0]);
}

// Three functions with no shared binding and no cross-file reference: each is its own
// community anchored in its own file, so nothing is pulled elsewhere. Scattering is about
// external pull, cohesion (which flags this file) about internal.
#[test]
fn scattered_ignores_a_bag_of_independent_functions() {
    assert_eq!(
        scattered(&[("julia", "c.jl", "p() = 1\nq() = 2\nr() = 3\n")]),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn scattered_respects_deadhead_ignore_file() {
    let foo = (
        "julia",
        "foo.jl",
        "# deadhead-ignore-file: scattered\nfa() = ay() + az()\nfb() = by() + bz()\n",
    );
    let findings = scattered(&[MOD, foo, A, B]);
    assert_eq!(findings.len(), 1);
    assert!(findings[0].suppressed);
}

// The score says how many communities a file's units are pulled into; each location names
// the file its unit is pulled toward, so a reader gets the move from the finding.
#[test]
fn scattered_labels_each_unit_with_the_file_its_community_is_anchored_in() {
    let f = &scattered(&[MOD, FOO, A, B])[0];
    let labels: Vec<_> = f
        .locations
        .iter()
        .map(|l| (l.unit.as_str(), l.label.as_str()))
        .collect();
    assert_eq!(
        labels,
        [("fa", "belongs with a.jl"), ("fb", "belongs with b.jl")]
    );
}

// A label is evidence a finding attaches to a site, so an ordinary per-file finding leaves
// it empty.
#[test]
fn a_location_carries_no_label_unless_a_finding_gives_it_one() {
    assert_eq!(deadhead_core::Location::new("f.jl", 3, "f").label, "");
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("a.jl"),
        "function f(a, b, c, d, e, g, h, i)\n    return a\nend\n",
    )
    .unwrap();
    let req = deadhead_core::AnalyzeRequest {
        config: deadhead_core::ConfigChoice::Given(deadhead_core::Config::default()),
        ..deadhead_core::AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..deadhead_core::AnalyzeRequest::new(vec![dir.path().to_owned()])
        }
    };
    let found = deadhead_core::analyze(&req, &deadhead_grammars::Registry::new())
        .unwrap()
        .findings;
    let hit: Vec<_> = found
        .iter()
        .filter(|f| f.metric == "parameter_count")
        .collect();
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].locations[0].label, "");
}

// A test file's units each pull toward the code they exercise, which is what a test file is
// for. foo.jl scatters from `src/`; the same file under Julia's `test/` is not scored.
#[test]
fn scattered_never_scores_a_unit_in_a_test_file() {
    let flagged = |dir: &str| {
        let m = format!("include(\"{dir}/foo.jl\")\ninclude(\"a.jl\")\ninclude(\"b.jl\")\n");
        let path = format!("{dir}/foo.jl");
        scattered(&[
            ("julia", "mod.jl", m.as_str()),
            ("julia", path.as_str(), FOO.2),
            A,
            B,
        ])
        .len()
    };
    assert_eq!(flagged("src"), 1);
    assert_eq!(flagged("test"), 0);
}
