//! Mermaid diagram export. Ports Dendro.jl's `test/mermaid.jl`, the items that need no git:
//! each builds a tiny corpus, renders one graph, and asserts the diagram carries the
//! expected nodes, edges and overlay classes. The renderers take a corpus context directly,
//! the shape the public `mermaid` wraps with a scan.

use crate::support::digests;
use crate::support::libraries;
use deadhead_testkit::write_files;

use std::collections::{BTreeMap, BTreeSet};

use deadhead_core::{
    AnalyzeRequest, Config, ConfigChoice, CorpusCx, EdgeDelta, FileEdge, Focus, Granularity,
    GraphKind, GraphRequest, UnitDelta, apply_renames, change_deltas, change_file, change_unit,
    mermaid, mermaid_clones, mermaid_coupling, mermaid_reachability, mmd_label, unit_deltas,
    unit_renames,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use digests::digest;
use libraries::chain;
use regex::Regex;
use tempfile::TempDir;

const MOD: (&str, &str, &str) = ("julia", "mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n");
const ENTRY: (&str, &str, &str) = ("julia", "a.jl", "export entry\nentry() = shared()\n");
const SHARED: (&str, &str, &str) = ("julia", "b.jl", "shared() = 1\n");
const UTIL: (&str, &str, &str) = (
    "julia",
    "a.jl",
    "export keep\nkeep() = util()\nutil() = 1\ndead() = util()\n",
);

fn has_class(out: &str, class: &str) -> bool {
    Regex::new(&format!(r"(?m)^  class \w+ {class}$"))
        .unwrap()
        .is_match(out)
}

fn coupling(spec: &[(&str, &str, &str)], granularity: Granularity, focus: Focus) -> String {
    let files = digest(spec);
    let config = Config::default();
    let cx = CorpusCx::new(&files, &config, &[]);
    mermaid_coupling(&cx, granularity, focus, 1)
}

fn reachability(spec: &[(&str, &str, &str)], focus: Focus, context: usize) -> String {
    let files = digest(spec);
    let config = Config::default();
    let cx = CorpusCx::new(&files, &config, &[]);
    mermaid_reachability(&cx, Granularity::Unit, focus, context)
}

#[test]
fn mermaid_coupling_unit_level_draws_cross_file_edges_and_communities() {
    let out = coupling(&[MOD, ENTRY, SHARED], Granularity::Unit, Focus::All);
    assert!(out.starts_with("flowchart LR"), "{out}");
    assert!(out.contains("entry"), "{out}");
    assert!(out.contains("shared"), "{out}");
    assert!(out.contains("-->"), "{out}");
    assert!(out.contains("subgraph community"), "{out}");
}

#[test]
fn mermaid_coupling_file_level_collapses_units_to_files() {
    let out = coupling(&[MOD, ENTRY, SHARED], Granularity::File, Focus::All);
    assert!(out.starts_with("flowchart LR"), "{out}");
    assert!(out.contains("a.jl"), "{out}");
    assert!(out.contains("b.jl"), "{out}");
    assert!(out.contains("-->"), "{out}");
}

#[test]
fn mermaid_reachability_flags_dead_defs_and_marks_roots() {
    let a = ("julia", "a.jl", "export keep\nkeep() = 1\ndead() = 2\n");
    let out = reachability(&[a], Focus::All, 1);
    assert!(out.starts_with("flowchart LR"), "{out}");
    assert!(out.contains("dead"), "{out}");
    assert!(out.contains("keep"), "{out}");
    assert!(has_class(&out, "dead"), "{out}");
    assert!(has_class(&out, "root"), "{out}");
}

#[test]
fn mermaid_clones_group_duplicated_functions_into_a_cluster() {
    let files = digest(&[
        ("julia", "a.jl", &chain("foo", 11)),
        ("julia", "b.jl", &chain("bar", 11)),
    ]);
    let config = Config::default();
    let cx = CorpusCx::new(&files, &config, &[]);
    let out = mermaid_clones(&cx, Granularity::Unit);
    assert!(out.starts_with("flowchart LR"), "{out}");
    assert!(out.contains("subgraph clone_"), "{out}");
    assert!(out.contains("foo"), "{out}");
    assert!(out.contains("bar"), "{out}");
}

#[test]
fn mermaid_reachability_focus_keeps_dead_defs_and_one_hop_of_context() {
    let out = reachability(&[UTIL], Focus::Findings, 1);
    assert!(out.contains("dead"), "{out}");
    assert!(out.contains("util"), "{out}");
    assert!(has_class(&out, "dead"), "{out}");
    assert!(has_class(&out, "context"), "{out}");
    assert!(!out.contains("keep"), "{out}");
}

#[test]
fn mermaid_reachability_focus_with_no_context_keeps_only_the_finding() {
    let out = reachability(&[UTIL], Focus::Findings, 0);
    assert!(out.contains("dead"), "{out}");
    assert!(!out.contains("util"), "{out}");
    assert!(!has_class(&out, "context"), "{out}");
}

#[test]
fn mermaid_coupling_focus_drops_nodes_when_nothing_is_flagged() {
    let focused = coupling(&[ENTRY, SHARED], Granularity::Unit, Focus::Findings);
    assert!(!focused.contains("subgraph community"), "{focused}");
    let all = coupling(&[ENTRY, SHARED], Granularity::Unit, Focus::All);
    assert!(all.contains("subgraph community"), "{all}");
}

/// The public entrypoint over a folder written from `files`, at `granularity`.
fn render(dir: &TempDir, kind: GraphKind, granularity: Granularity, focus: Focus) -> String {
    let request = GraphRequest {
        scan: AnalyzeRequest {
            config: ConfigChoice::Given(Config::default()),
            ..AnalyzeRequest {
                scripts: Some(LuaHost::builtin()),
                ..AnalyzeRequest::new(vec![dir.path().to_owned()])
            }
        },
        kind,
        granularity,
        focus,
        context: 1,
    };
    mermaid(&request, &Registry::new()).unwrap()
}

fn folder(files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().unwrap();
    write_files(dir.path(), files);
    dir
}

#[test]
fn mermaid_focus_defaults_on_at_unit_granularity_off_at_file() {
    let dir = folder(&[(UTIL.1, UTIL.2)]);
    let auto = render(
        &dir,
        GraphKind::Reachability,
        Granularity::Unit,
        Focus::Auto,
    );
    assert!(!auto.contains("keep"), "{auto}");
    let all = render(&dir, GraphKind::Reachability, Granularity::Unit, Focus::All);
    assert!(all.contains("keep"), "{all}");
}

#[test]
fn mermaid_escapes_a_quote_in_a_node_label() {
    assert_eq!(mmd_label("a\"b"), "a#quot;b");
    assert_eq!(mmd_label("one\ntwo"), "one two");
}

#[test]
fn mermaid_renders_an_empty_corpus_as_a_valid_diagram() {
    let dir = TempDir::new().unwrap();
    let out = render(&dir, GraphKind::Coupling, Granularity::File, Focus::Auto);
    assert!(out.starts_with("flowchart LR"), "{out}");
}

#[test]
fn mermaid_output_is_the_same_at_any_thread_count() {
    let mut files: Vec<(String, String)> = vec![(
        "mod.jl".to_owned(),
        (0..12).fold(String::new(), |s, i| s + &format!("include(\"f{i}.jl\")\n")),
    )];
    for i in 0..12 {
        let next = (i + 1) % 12;
        files.push((
            format!("f{i}.jl"),
            format!(
                "export g{i}\ng{i}() = g{next}() + h{i}()\nh{i}() = g{next}()\n{}",
                chain(&format!("c{i}"), 11)
            ),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let dir = folder(&refs);
    for kind in [
        GraphKind::Coupling,
        GraphKind::Reachability,
        GraphKind::Clones,
    ] {
        for granularity in [Granularity::File, Granularity::Unit] {
            let at = |threads| {
                let request = GraphRequest {
                    scan: AnalyzeRequest {
                        config: ConfigChoice::Given(Config::default()),
                        threads: Some(threads),
                        ..AnalyzeRequest {
                            scripts: Some(LuaHost::builtin()),
                            ..AnalyzeRequest::new(vec![dir.path().to_owned()])
                        }
                    },
                    kind: kind.clone(),
                    granularity,
                    focus: Focus::All,
                    context: 1,
                };
                mermaid(&request, &Registry::new()).unwrap()
            };
            assert_eq!(at(1), at(4), "{kind:?} {granularity:?}");
        }
    }
}

// The change view: the file graph at a base ref against the file graph at the working
// tree. Only the edges whose weight moved are drawn, with the state carried by the arrow.

fn edge(weight: usize, names: &[&str]) -> FileEdge {
    FileEdge {
        weight,
        names: names.iter().map(|&n| n.to_owned()).collect(),
        name_count: names.len(),
        declared: Vec::new(),
    }
}

fn key(a: &str, b: &str) -> (String, String) {
    (a.to_owned(), b.to_owned())
}

#[test]
fn change_deltas_report_an_added_dropped_and_reweighted_edge() {
    let base = BTreeMap::from([
        (key("a.jl", "b.jl"), edge(3, &["old"])),
        (key("a.jl", "c.jl"), edge(2, &["gone"])),
        (key("b.jl", "c.jl"), edge(1, &["same"])),
    ]);
    let head = BTreeMap::from([
        (key("a.jl", "b.jl"), edge(5, &["fresh", "old"])),
        (key("d.jl", "b.jl"), edge(1, &["born"])),
        (key("b.jl", "c.jl"), edge(1, &["same"])),
    ]);
    let deltas = change_deltas(&base, &head);
    // The unchanged edge is absent: a diagram of everything is the coupling view.
    let ends: Vec<_> = deltas
        .iter()
        .map(|d| (d.from.as_str(), d.to.as_str()))
        .collect();
    assert_eq!(ends, [("a.jl", "b.jl"), ("a.jl", "c.jl"), ("d.jl", "b.jl")]);
    let weights: Vec<_> = deltas.iter().map(|d| (d.base, d.head)).collect();
    assert_eq!(weights, [(3, 5), (2, 0), (0, 1)]);
    // Only the names the edge gained, so a thickened edge says what arrived on it.
    assert_eq!(deltas[0].names, ["fresh"]);
    assert_eq!(deltas[2].names, ["born"]);
}

fn edge_delta((from, to): (&str, &str), (base, head): (usize, usize), names: &[&str]) -> EdgeDelta {
    EdgeDelta {
        from: from.to_owned(),
        to: to.to_owned(),
        base,
        head,
        names: names.iter().map(|&n| n.to_owned()).collect(),
    }
}

#[test]
fn change_view_draws_growth_thick_and_shrinkage_dotted() {
    let out = change_file(
        &[
            edge_delta(("a.jl", "b.jl"), (0, 2), &["born"]),
            edge_delta(("a.jl", "c.jl"), (3, 5), &["fresh"]),
            edge_delta(("b.jl", "c.jl"), (4, 1), &[]),
            edge_delta(("c.jl", "d.jl"), (2, 0), &[]),
        ],
        &BTreeMap::new(),
    );
    assert!(out.starts_with("flowchart LR"), "{out}");
    assert!(out.contains("==>|new: born|"), "{out}");
    assert!(out.contains("==>|+2 fresh|"), "{out}");
    assert!(out.contains("-.->|-3|"), "{out}");
    assert!(out.contains("-.->|gone|"), "{out}");
}

// Two files sharing a basename read apart: a file is labelled by its path.
#[test]
fn change_view_labels_a_file_by_its_path() {
    let out = change_file(
        &[edge_delta(("app/m.js", "lib/m.js"), (0, 1), &["born"])],
        &BTreeMap::new(),
    );
    let found = labels(&out);
    assert!(found.contains(&"app/m.js".to_owned()), "{out}");
    assert!(found.contains(&"lib/m.js".to_owned()), "{out}");
}

// The within-file half of the change view. The file graph goes quiet when an edit stays
// inside one file, so the unit granularity diffs each file's own binding edges instead.

type UnitKey = (String, String);

fn ukey(file: &str, name: &str) -> UnitKey {
    (file.to_owned(), name.to_owned())
}

fn uedges(pairs: &[(&str, &str, f64)]) -> BTreeMap<(UnitKey, UnitKey), f64> {
    pairs
        .iter()
        .map(|&(a, b, w)| ((ukey("a.jl", a), ukey("a.jl", b)), w))
        .collect()
}

fn digests(pairs: &[(&str, &[u64])]) -> BTreeMap<UnitKey, BTreeSet<u64>> {
    pairs
        .iter()
        .map(|&(name, ds)| (ukey("a.jl", name), ds.iter().copied().collect()))
        .collect()
}

#[test]
fn unit_deltas_key_by_name_and_keep_the_file_they_sit_in() {
    let base = uedges(&[("run", "helper", 2.0), ("run", "gone", 1.0)]);
    let head = uedges(&[("run", "helper", 5.0), ("run", "born", 1.0)]);
    let deltas = unit_deltas(&base, &head);
    let ends: Vec<_> = deltas
        .iter()
        .map(|d| (d.file.as_str(), d.from.as_str(), d.to.as_str()))
        .collect();
    assert_eq!(
        ends,
        [
            ("a.jl", "run", "born"),
            ("a.jl", "run", "gone"),
            ("a.jl", "run", "helper")
        ]
    );
    let weights: Vec<_> = deltas.iter().map(|d| (d.base, d.head)).collect();
    assert_eq!(weights, [(0.0, 1.0), (1.0, 0.0), (2.0, 5.0)]);
}

#[test]
fn a_renamed_unit_with_an_unchanged_body_is_one_node_not_two() {
    // `old` becomes `new` with the same body, so the digests match and the pair is one unit.
    let basedig = digests(&[("old", &[7]), ("run", &[9])]);
    let headdig = digests(&[("new", &[7]), ("run", &[9])]);
    let renames = unit_renames(&basedig, &headdig);
    assert_eq!(
        renames,
        BTreeMap::from([(ukey("a.jl", "old"), ukey("a.jl", "new"))])
    );

    // A rename alone leaves the edge set unmoved, so the file has nothing to report.
    let base = uedges(&[("run", "old", 1.0)]);
    let head = uedges(&[("run", "new", 1.0)]);
    assert_eq!(
        unit_deltas(&apply_renames(&base, &renames), &head),
        [] as [deadhead_core::UnitDelta; 0]
    );
}

#[test]
fn a_digest_shared_by_two_units_is_no_evidence_of_a_rename() {
    // Two identical stubs renamed at once: the pairing is ambiguous, so neither is claimed.
    let basedig = digests(&[("one", &[7]), ("two", &[7])]);
    let headdig = digests(&[("uno", &[7]), ("dos", &[7])]);
    assert!(unit_renames(&basedig, &headdig).is_empty());
}

fn unit_delta(file: &str, (from, to): (&str, &str), (base, head): (f64, f64)) -> UnitDelta {
    UnitDelta {
        file: file.to_owned(),
        from: from.to_owned(),
        to: to.to_owned(),
        base,
        head,
    }
}

#[test]
fn unit_change_view_boxes_each_file_and_shares_the_arrow_vocabulary() {
    let out = change_unit(
        &[
            unit_delta("a.jl", ("run", "born"), (0.0, 1.0)),
            unit_delta("a.jl", ("run", "helper"), (2.0, 5.0)),
            unit_delta("b.jl", ("main", "dropped"), (1.0, 0.0)),
        ],
        &BTreeMap::new(),
    );
    assert!(out.starts_with("flowchart LR"), "{out}");
    assert!(out.contains("subgraph"), "{out}");
    assert!(out.contains("a.jl"), "{out}");
    assert!(out.contains("b.jl"), "{out}");
    assert!(out.contains("==>|new|"), "{out}");
    assert!(out.contains("==>|+3|"), "{out}");
    assert!(out.contains("-.->|gone|"), "{out}");
}

#[test]
fn unit_change_view_names_the_unit_a_rename_came_from() {
    let was = BTreeMap::from([(ukey("a.jl", "renamed"), "original".to_owned())]);
    let out = change_unit(&[unit_delta("a.jl", ("run", "renamed"), (0.0, 1.0))], &was);
    assert!(out.contains("renamed (was original)"), "{out}");
}

#[test]
fn a_split_weight_reads_to_one_decimal() {
    let out = change_unit(
        &[unit_delta("a.jl", ("run", "helper"), (1.0, 2.5))],
        &BTreeMap::new(),
    );
    assert!(out.contains("==>|+1.5|"), "{out}");
}

/// Every `subgraph <id>` and node `<id>[` the diagram declares, in order.
fn declared_ids(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let l = l.strip_prefix("subgraph ").unwrap_or(l);
            l.find("[\"").map(|i| l[..i].to_owned())
        })
        .collect()
}

#[test]
fn unit_change_view_gives_every_file_and_unit_its_own_id() {
    let out = change_unit(
        &[
            unit_delta("sub/日本.py", ("gamma", "h"), (0.0, 1.0)),
            unit_delta("sub/中国.py", ("delta", "k"), (0.0, 1.0)),
            unit_delta("a-b.py", ("f", "g"), (0.0, 1.0)),
            unit_delta("a_b.py", ("f", "g"), (0.0, 1.0)),
            unit_delta("a.py", ("b_py", "c"), (0.0, 1.0)),
            unit_delta("a.py/b.py", ("f", "g"), (0.0, 1.0)),
        ],
        &BTreeMap::new(),
    );
    let ids = declared_ids(&out);
    let distinct: BTreeSet<&String> = ids.iter().collect();
    assert_eq!(distinct.len(), ids.len(), "{out}");
    assert_eq!(ids.len(), 6 + 12, "{out}");
}

/// Each node or subgraph label the diagram declares, in order.
fn labels(out: &str) -> Vec<String> {
    let re = Regex::new(r#"\["([^"]*)"\]"#).unwrap();
    re.captures_iter(out).map(|c| c[1].to_owned()).collect()
}

// Two files sharing a basename read apart: each file is labelled by its path below the
// scan root, at both granularities of both views.
#[test]
fn a_file_is_labelled_by_its_path_below_the_scan_root() {
    let spec = [
        (
            "julia",
            "src/mod.jl",
            "include(\"a/util.jl\")\ninclude(\"b/util.jl\")\n",
        ),
        ("julia", "src/a/util.jl", "export f\nf() = g()\n"),
        ("julia", "src/b/util.jl", "g() = 1\n"),
    ];
    let files = digest(&spec);
    let config = Config::default();
    let roots = [std::path::PathBuf::from("src")];
    let cx = CorpusCx::new(&files, &config, &[]).with_roots(&roots);
    for out in [
        mermaid_reachability(&cx, Granularity::Unit, Focus::All, 1),
        mermaid_reachability(&cx, Granularity::File, Focus::All, 1),
        mermaid_coupling(&cx, Granularity::File, Focus::All, 1),
    ] {
        let found = labels(&out);
        assert!(found.contains(&"a/util.jl".to_owned()), "{out}");
        assert!(found.contains(&"b/util.jl".to_owned()), "{out}");
    }
}

// A coupling subgraph is a community, titled by its number and the file most of its units
// sit in, so two communities mostly in one file read apart.
#[test]
fn a_coupling_subgraph_is_titled_as_a_community() {
    let out = coupling(&[MOD, ENTRY, SHARED], Granularity::Unit, Focus::All);
    let title_line =
        Regex::new(r#"(?m)^  subgraph community_(\d+)\["community (\d+) \(mostly [ab]\.jl\)"\]$"#)
            .unwrap();
    let titles: Vec<_> = title_line.captures_iter(&out).collect();
    assert!(!titles.is_empty(), "{out}");
    assert!(titles.iter().all(|c| c[1] == c[2]), "{out}");
}
