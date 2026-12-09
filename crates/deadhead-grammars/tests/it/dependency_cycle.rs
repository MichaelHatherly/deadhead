//! `:dependency_cycle` over inline corpora. Ports Dendro.jl's `test/dependency_cycle.jl`;
//! the ratchet item lives with the other git-backed gate tests in `deadhead-git/tests/it/gate.rs`.

use crate::support::digests;

use std::fmt::Write as _;
use std::fs;

use deadhead_core::{
    AnalyzeRequest, Band, CYCLE_LOCATIONS_MAX, ConfigChoice, ConfigSources, FileDigest, FileGraph,
    Finding, MIN_CYCLE_COMPONENTS, Reading, analyze, build_file_graph, cluster_dependency_cycles,
    corpus_symbols, resolve_linkage, strong_components,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use digests::digest;

fn graph(spec: &[(String, String)]) -> (Vec<FileDigest>, FileGraph) {
    let spec: Vec<(&str, &str, &str)> = spec
        .iter()
        .map(|(p, s)| ("julia", p.as_str(), s.as_str()))
        .collect();
    let files = digest(&spec);
    let table = corpus_symbols(&files);
    let fg = build_file_graph(&files, &table, &resolve_linkage(&files, &table));
    (files, fg)
}

fn cycles(spec: &[(String, String)], band: (usize, usize)) -> Vec<Finding> {
    let (files, fg) = graph(spec);
    let reading = Reading {
        band,
        cut: 0.95,
        min_files: MIN_CYCLE_COMPONENTS,
    };
    cluster_dependency_cycles(&files, &fg, &reading).findings
}

fn pairs(spec: &[(&str, &str)]) -> Vec<(String, String)> {
    spec.iter()
        .map(|&(p, s)| (p.to_owned(), s.to_owned()))
        .collect()
}

fn cuts(f: &Finding) -> Vec<(&str, &str)> {
    f.locations
        .iter()
        .map(|l| (l.file.as_str(), l.unit.as_str()))
        .collect()
}

/// `{from}.jl` including `{to}.jl` and naming `g{to}` once.
fn ring(from: &str, to: &str) -> (String, String) {
    (
        format!("{from}.jl"),
        format!("include(\"{to}.jl\")\nf{from}(x) = g{to}(x)\ng{from}(y) = y\n"),
    )
}

const A3: &str = "include(\"b.jl\")\nfa(x) = gb(x) + gb(x + 1) + gb(x + 2)\nga(y) = y\n";
const B3: &str = "include(\"c.jl\")\nfb(x) = gc(x) + gc(x + 1) + gc(x + 2)\ngb(y) = y\n";
const A2: &str = "include(\"b.jl\")\nfa(x) = gb(x) + gb(x + 1)\nga(y) = y\n";
const B2: &str = "include(\"c.jl\")\nfb(x) = gc(x) + gc(x + 1)\ngb(y) = y\n";
const C1: &str = "include(\"a.jl\")\nfc(x) = ga(x)\ngc(y) = y\n";

// a leans hard on b, b on c, and c names one thing in a: the one reference is the cut.
#[test]
fn a_three_file_cycle_is_reported_as_the_weak_edge_that_breaks_it() {
    let found = cycles(&pairs(&[("a.jl", A3), ("b.jl", B3), ("c.jl", C1)]), (2, 4));
    assert_eq!(found.len(), 1);
    // The score is the component size.
    assert_eq!(found[0].value, Some(3));
    // One cut, at the include statement admitting the edge.
    let sites: Vec<_> = found[0]
        .locations
        .iter()
        .map(|l| (l.file.as_str(), l.line))
        .collect();
    assert_eq!(sites, [("c.jl", 1)]);
    assert_eq!(found[0].locations[0].unit, "cut -> a.jl");
}

// Four heavy edges round the ring and one light one closing it.
#[test]
fn a_five_file_cycle_names_its_weak_link() {
    let heavy = |from: &str, to: &str| {
        (
            format!("{from}.jl"),
            format!(
                "include(\"{to}.jl\")\nf{from}(x) = g{to}(x) + g{to}(x + 1) + g{to}(x + 2)\ng{from}(y) = y\n"
            ),
        )
    };
    let mut spec = vec![
        heavy("a", "b"),
        heavy("b", "c"),
        heavy("c", "d"),
        heavy("d", "e"),
    ];
    spec.push(ring("e", "a"));
    let found = cycles(&spec, (2, 6));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].value, Some(5));
    assert_eq!(cuts(&found[0]), [("e.jl", "cut -> a.jl")]);
}

#[test]
fn a_layered_corpus_with_no_cycle_reports_nothing() {
    let spec = pairs(&[("a.jl", A2), ("b.jl", B2), ("c.jl", "gc(y) = y\n")]);
    assert_eq!(cycles(&spec, (2, 4)), [] as [deadhead_core::Finding; 0]);
}

#[test]
fn two_disjoint_cycles_are_two_findings() {
    let spec = vec![
        ring("a", "b"),
        ring("b", "a"),
        ring("p", "q"),
        ring("q", "r"),
        ring("r", "p"),
    ];
    let found = cycles(&spec, (2, 4));
    assert_eq!(found.len(), 2);
    let values: Vec<_> = found.iter().map(|f| f.value).collect();
    assert_eq!(values, [Some(3), Some(2)]);
    let names = ["a.jl", "b.jl", "p.jl", "q.jl", "r.jl"];
    assert!(
        found
            .iter()
            .flat_map(|f| &f.locations)
            .all(|l| names.contains(&l.file.as_str()))
    );
}

// Eight files each referencing every other: 28 edges point backwards whatever the
// arrangement, so the finding names the tangle rather than a truncated list of cuts.
fn tangle() -> Vec<(String, String)> {
    let names: Vec<String> = (1..=8).map(|i| format!("t{i}")).collect();
    names
        .iter()
        .map(|me| {
            let others: Vec<&String> = names.iter().filter(|o| *o != me).collect();
            let mut src = String::new();
            for o in &others {
                let _ = writeln!(src, "include(\"{o}.jl\")");
            }
            let calls: Vec<String> = others.iter().map(|o| format!("g{o}(x)")).collect();
            let _ = write!(src, "f{me}(x) = {}\ng{me}(y) = y\n", calls.join(""));
            (format!("{me}.jl"), src)
        })
        .collect()
}

#[test]
fn a_component_too_tangled_to_cut_reports_the_tangle() {
    let found = cycles(&tangle(), (2, 4));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].value, Some(8));
    assert_eq!(found[0].locations.len(), CYCLE_LOCATIONS_MAX);
    assert!(
        found[0]
            .locations
            .iter()
            .all(|l| l.unit == "tangled: 28 cuts")
    );
    // Every member has the same degree, so the path breaks the tie.
    let files: Vec<_> = found[0].locations.iter().map(|l| l.file.as_str()).collect();
    assert_eq!(
        files,
        ["t1.jl", "t2.jl", "t3.jl", "t4.jl", "t5.jl", "t6.jl"]
    );
}

// Accepted, not hidden: the finding stays in the vector carrying its mark.
#[test]
fn a_cycle_finding_is_suppressible_inline() {
    let c = format!("# deadhead-ignore: dependency_cycle\n{C1}");
    let found = cycles(&pairs(&[("a.jl", A2), ("b.jl", B2), ("c.jl", &c)]), (2, 4));
    assert_eq!(found.len(), 1);
    assert!(found[0].suppressed);
}

// The busiest member is not a stable anchor: an unrelated edit can promote another, so a
// directive at any location the finding names accepts the cycle.
#[test]
fn a_directive_at_any_cycle_location_suppresses_it() {
    let mut spec = tangle();
    spec[2].1 = format!("# deadhead-ignore: dependency_cycle\n{}", spec[2].1);
    let found = cycles(&spec, (2, 4));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].locations[2].file, "t3.jl");
    assert!(found[0].suppressed);
}

// Removing the heavy edge would be a far larger edit for the same acyclic result.
#[test]
fn the_feedback_set_cuts_the_light_edge_not_the_heavy_one() {
    let spec = pairs(&[
        (
            "a.jl",
            "include(\"b.jl\")\nfa(x) = gb(x) + gb(x + 1) + gb(x + 2) + gb(x + 3)\nga(y) = y\n",
        ),
        ("b.jl", "include(\"a.jl\")\nfb(x) = ga(x)\ngb(y) = y\n"),
    ]);
    let found = cycles(&spec, (2, 4));
    assert_eq!(found.len(), 1);
    assert_eq!(cuts(&found[0]), [("b.jl", "cut -> a.jl")]);
}

// The band is positional in the config, so this pins that it lands on this metric.
#[test]
fn a_config_band_reaches_the_cycle_rule() {
    let dir = tempfile::TempDir::new().unwrap();
    for (name, src) in [("a.jl", A2), ("b.jl", B2), ("c.jl", C1)] {
        fs::write(dir.path().join(name), src).unwrap();
    }
    let toml = dir.path().join("c.toml");
    fs::write(&toml, "[bands]\ndependency_cycle = [2, 3]\n").unwrap();
    let run = |explicit: Option<std::path::PathBuf>| -> Vec<Finding> {
        let req = AnalyzeRequest {
            config: ConfigChoice::Discover(ConfigSources {
                global: None,
                toplevel: None,
                explicit,
            }),
            ..AnalyzeRequest {
                scripts: Some(LuaHost::builtin()),
                ..AnalyzeRequest::new(vec![dir.path().to_owned()])
            }
        };
        let found = analyze(&req, &Registry::new()).unwrap().findings;
        found
            .iter()
            .filter(|f| f.metric == "dependency_cycle")
            .cloned()
            .collect()
    };
    assert_eq!(run(None), [] as [deadhead_core::Finding; 0]);
    let tuned = run(Some(toml));
    assert_eq!(tuned.len(), 1);
    assert_eq!(tuned[0].value, Some(3));
    assert_eq!(tuned[0].absolute, Band::High);
}

// a -> b carries one reference, b -> c five, c -> a three. The weighted arrangement cuts
// a -> b; flatten the weights and the index tie-break would cut c -> a instead.
#[test]
fn the_reference_count_not_the_node_order_picks_the_cut() {
    let spec = pairs(&[
        ("a.jl", "include(\"b.jl\")\nfa(x) = gb(x)\nga(y) = y\n"),
        (
            "b.jl",
            "include(\"c.jl\")\nfb(x) = gc(x) + gc(x + 1) + gc(x + 2) + gc(x + 3) + gc(x + 4)\ngb(y) = y\n",
        ),
        (
            "c.jl",
            "include(\"a.jl\")\nfc(x) = ga(x) + ga(x + 1) + ga(x + 2)\ngc(y) = y\n",
        ),
    ]);
    let (_, fg) = graph(&spec);
    assert_eq!(fg.edges[&(0, 1)].weight, 1);
    assert_eq!(fg.edges[&(1, 2)].weight, 5);
    assert_eq!(fg.edges[&(2, 0)].weight, 3);
    let found = cycles(&spec, (2, 4));
    assert_eq!(cuts(&found[0]), [("a.jl", "cut -> b.jl")]);
}

// Six two-file cycles and one four-file cycle, all under the default band: the
// corpus-relative half reports the outlier.
#[test]
fn the_percentile_carries_a_small_cycle_the_band_leaves_alone() {
    let mut spec = Vec::new();
    for i in 1..=6 {
        spec.push(ring(&format!("p{i}a"), &format!("p{i}b")));
        spec.push(ring(&format!("p{i}b"), &format!("p{i}a")));
    }
    for (i, next) in [(1, 2), (2, 3), (3, 4), (4, 1)] {
        spec.push(ring(&format!("q{i}"), &format!("q{next}")));
    }
    let found = cycles(&spec, (5, 10));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].value, Some(4));
    assert_eq!(found[0].absolute, Band::Ok);
    assert_eq!(found[0].percentile, Some(1.0));
}

// Depth is the corpus file count, so a monorepo-sized chain must report rather than
// overflow the stack.
#[test]
fn the_component_walk_is_bounded_by_the_graph_not_by_the_stack() {
    let n = 250_000;
    let mut adj: Vec<Vec<usize>> = (0..n).map(|v| vec![v + 1]).collect();
    adj[n - 1] = vec![n - 2];
    let comps = strong_components(&adj);
    // One component per chain node, plus the pair at the end closing into one.
    assert_eq!(comps.len(), n - 1);
    let big: Vec<_> = comps.iter().filter(|c| c.len() > 1).collect();
    assert_eq!(big, [&vec![n - 2, n - 1]]);
}

// An even two-file cycle leaves the arrangement to its tie-break, which reads the files in
// path order whatever order the corpus walk found them in: a directory's files come before
// its subdirectories in the walk, so here the walk and the path order disagree.
#[test]
fn an_even_cycle_breaks_its_tie_in_path_order() {
    let spec = pairs(&[
        ("z.jl", "include(\"a/x.jl\")\nfz(x) = gx(x)\ngz(y) = y\n"),
        ("a/x.jl", "include(\"../z.jl\")\nfx(x) = gz(x)\ngx(y) = y\n"),
    ]);
    let found = cycles(&spec, (2, 4));
    assert_eq!(cuts(&found[0]), [("z.jl", "cut -> a/x.jl")]);
}
