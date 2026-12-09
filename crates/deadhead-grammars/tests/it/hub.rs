//! `:hub` over inline corpora. Ports Dendro.jl's `test/hub.jl`; the ratchet item lives with
//! the other git-backed gate tests in `deadhead-git/tests/it/gate.rs`.

use crate::support::digests;

use std::fmt::Write as _;

use deadhead_core::{
    Band, Finding, FindingKind, MIN_HUB_CORPUS_FILES, Reading, build_file_graph, cluster_hub,
    corpus_symbols, resolve_linkage,
};
use digests::digest;

/// `:hub` over a Julia corpus spliced from a leading `mod.jl`, under band `(2, 3)`.
fn hubs(sources: &[(&str, &str)], min_files: usize) -> (usize, Vec<Finding>) {
    let mut includes = String::new();
    for (p, _) in sources {
        let _ = writeln!(includes, "include(\"{p}\")");
    }
    let mut spec = vec![("julia", "mod.jl", includes.as_str())];
    spec.extend(sources.iter().map(|&(p, s)| ("julia", p, s)));
    let files = digest(&spec);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    let fg = build_file_graph(&files, &table, &linkage);
    let reading = Reading {
        band: (2, 3),
        cut: 0.95,
        min_files,
    };
    (
        fg.len(),
        cluster_hub(&files, &fg, &table, &linkage, &reading).findings,
    )
}

fn only(found: Vec<Finding>) -> Finding {
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

fn sites(f: &Finding) -> Vec<(&str, usize, &str)> {
    f.locations
        .iter()
        .map(|l| (l.file.as_str(), l.line, l.unit.as_str()))
        .collect()
}

const HUB: &str = "ha(x) = d1(x)\nhb(x) = d2(x)\nhc(x) = d3(x)\nhd(x) = d1(x) + d2(x)\n";
const DEPS: [(&str, &str); 3] = [
    ("dep1.jl", "d1(x) = x\n"),
    ("dep2.jl", "d2(x) = x\n"),
    ("dep3.jl", "d3(x) = x\n"),
];

/// hub.jl is reached by four files and reaches three; util.jl is reached by four and
/// reaches none; orch.jl reaches four and is reached by none. `ha`/`hb` serve x1 and x2,
/// `hc`/`hd` y1 and y2.
fn crossing() -> Vec<(&'static str, &'static str)> {
    let mut sources = vec![
        ("hub.jl", HUB),
        ("util.jl", "u1(x) = x\n"),
        ("orch.jl", "o1(x) = d1(x) + d2(x) + d3(x) + u1(x)\n"),
    ];
    sources.extend(DEPS);
    sources.extend([
        ("x1.jl", "x1a(x) = ha(x) + hb(x) + u1(x)\n"),
        ("x2.jl", "x2a(x) = ha(x) + hb(x) + u1(x)\n"),
        ("y1.jl", "y1a(x) = hc(x) + hd(x) + u1(x)\n"),
        ("y2.jl", "y2a(x) = hc(x) + hd(x) + u1(x)\n"),
    ]);
    sources
}

// Only the conjunction is the crossing, which is what `min(fan_in, fan_out)` encodes.
#[test]
fn hub_flags_a_crossing_and_leaves_a_utility_and_an_orchestrator_alone() {
    let f = only(hubs(&crossing(), 5).1);
    assert_eq!(f.metric, "hub");
    assert_eq!(f.kind, FindingKind::Scalar);
    assert_eq!(f.value, Some(3));
    assert_eq!(f.absolute, Band::High);
    // One file crosses at all, too few to rank against.
    assert_eq!(f.percentile, None);
    // The file, then one representative per audience, sharing no consumer.
    assert_eq!(
        sites(&f),
        [("hub.jl", 1, ""), ("hub.jl", 1, "ha"), ("hub.jl", 3, "hc")]
    );
}

// Every consumer reaches every definition, so the audiences overlap into one group: a hub
// that does not split is reported as the file alone.
#[test]
fn hub_proposes_no_split_when_one_audience_consumes_the_whole_file() {
    let whole = "ha(x) + hb(x) + hc(x) + hd(x) + u1(x)";
    let consumers: Vec<(String, String)> = ["x1", "x2", "y1", "y2"]
        .iter()
        .map(|n| (format!("{n}.jl"), format!("{n}a(x) = {whole}\n")))
        .collect();
    let mut sources = vec![("hub.jl", HUB), ("util.jl", "u1(x) = x\n")];
    sources.extend(DEPS);
    sources.extend(consumers.iter().map(|(p, s)| (p.as_str(), s.as_str())));
    let f = only(hubs(&sources, 5).1);
    assert_eq!(f.value, Some(3));
    assert_eq!(sites(&f), [("hub.jl", 1, "")]);
}

// `hc` serves y1 alone and `hd` y2 alone: groups of one definition and one consumer are
// ordinary use, not seams, so one audience survives and no split is proposed.
#[test]
fn hub_names_no_audience_built_from_singletons() {
    let mut sources = vec![("hub.jl", HUB)];
    sources.extend(DEPS);
    sources.extend([
        ("x1.jl", "x1a(x) = ha(x) + hb(x)\n"),
        ("x2.jl", "x2a(x) = ha(x) + hb(x)\n"),
        ("y1.jl", "y1a(x) = hc(x)\n"),
        ("y2.jl", "y2a(x) = hd(x)\n"),
    ]);
    let f = only(hubs(&sources, 5).1);
    assert_eq!(f.value, Some(3));
    assert_eq!(sites(&f), [("hub.jl", 1, "")]);
}

fn small(hub: &'static str) -> Vec<(&'static str, &'static str)> {
    let mut sources = vec![("hub.jl", hub)];
    sources.extend(DEPS);
    sources.extend([
        ("x1.jl", "x1a(x) = ha(x)\n"),
        ("x2.jl", "x2a(x) = hb(x)\n"),
        ("x3.jl", "x3a(x) = hc(x)\n"),
    ]);
    sources
}

// In a small corpus every file touches most of the others, so the reading says nothing.
#[test]
fn hub_does_not_score_a_corpus_below_the_file_floor() {
    let sources = small("ha(x) = d1(x)\nhb(x) = d2(x)\nhc(x) = d3(x)\n");
    let (n, found) = hubs(&sources, MIN_HUB_CORPUS_FILES);
    assert!(n < MIN_HUB_CORPUS_FILES);
    assert_eq!(found, [] as [deadhead_core::Finding; 0]);
    // The same corpus scores once the floor is lowered, so the floor silenced it.
    assert_ne!(hubs(&sources, 5).1, [] as [deadhead_core::Finding; 0]);
}

#[test]
fn hub_respects_deadhead_ignore_file() {
    let sources =
        small("# deadhead-ignore-file: hub\nha(x) = d1(x)\nhb(x) = d2(x)\nhc(x) = d3(x)\n");
    assert!(only(hubs(&sources, 5).1).suppressed);
}

// The anchor is the file, so it carries no label; each representative names who it serves.
#[test]
fn hub_labels_each_audience_representative_with_the_files_consuming_it() {
    let f = only(hubs(&crossing(), 5).1);
    let labels: Vec<_> = f
        .locations
        .iter()
        .map(|l| (l.unit.as_str(), l.label.as_str()))
        .collect();
    assert_eq!(
        labels,
        [
            ("", ""),
            ("ha", "used by x1.jl, x2.jl"),
            ("hc", "used by y1.jl, y2.jl"),
        ]
    );
}
