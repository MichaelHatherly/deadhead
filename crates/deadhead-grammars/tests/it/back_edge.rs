//! `:back_edge` over inline corpora. Ports Dendro.jl's `test/back_edge.jl`; the ratchet item
//! lives with the other git-backed gate tests in `deadhead-git/tests/it/gate.rs`.

use crate::support::digests;

use std::fmt::Write as _;
use std::fs;

use deadhead_core::{
    AnalyzeRequest, BACK_EDGE_EDGE_CAP, BACK_EDGE_MIN_MAJOR, Band, Config, ConfigChoice, Finding,
    MIN_BACK_EDGE_PAIRS, Reading, analyze, build_file_graph, cluster_back_edge, corpus_symbols,
    resolve_linkage,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use digests::digest;

/// `:back_edge` over Julia `(path, source)` pairs, under `band` and the given floors.
fn back_edge(
    spec: &[(String, String)],
    band: (usize, usize),
    min_major: usize,
    pairs: usize,
) -> Vec<Finding> {
    let spec: Vec<(&str, &str, &str)> = spec
        .iter()
        .map(|(p, s)| ("julia", p.as_str(), s.as_str()))
        .collect();
    let files = digest(&spec);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    let fg = build_file_graph(&files, &table, &linkage);
    let reading = Reading {
        band,
        cut: 0.95,
        min_files: pairs,
    };
    cluster_back_edge(&files, &fg, &table, &linkage, &reading, min_major).findings
}

fn defaults(spec: &[(String, String)], band: (usize, usize)) -> Vec<Finding> {
    back_edge(spec, band, BACK_EDGE_MIN_MAJOR, MIN_BACK_EDGE_PAIRS)
}

fn pairs(spec: &[(&str, &str)]) -> Vec<(String, String)> {
    spec.iter()
        .map(|&(p, s)| (p.to_owned(), s.to_owned()))
        .collect()
}

/// `n` calls of `call` joined by ` + `.
fn sum(call: &str, n: usize) -> String {
    vec![call; n].join(" + ")
}

fn only(found: Vec<Finding>) -> Finding {
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

/// api/render.jl leaning on core `heavy` times through `usec`.
fn api(heavy: &str) -> (String, String) {
    (
        "api/render.jl".to_owned(),
        format!("include(\"../core/core.jl\")\nrender(y) = y\nusec(x) = {heavy}\n"),
    )
}

// core/ <- api/ <- cli/ is the grain: api leans hard on core, cli on api. The planted
// reference from core back into api is the anomaly.
#[test]
fn back_edge_flags_the_minority_direction_of_a_dominated_pair() {
    let heavy = format!("{} + {}", sum("core_a(x)", 10), sum("core_b(x)", 10));
    let mut spec = pairs(&[
        (
            "core/core.jl",
            "include(\"../api/render.jl\")\ncore_a(x) = x\ncore_b(x) = x\ncore_c(x) = render(x)\n",
        ),
        (
            "cli/main.jl",
            "include(\"../api/render.jl\")\nmain(x) = usec(x) + render(x)\n",
        ),
    ]);
    spec.insert(1, api(&heavy));
    let finding = only(defaults(&spec, (85, 95)));
    // api names core 20 times, core names api once: 95% of the traffic runs one way.
    assert_eq!(finding.metric, "back_edge");
    assert_eq!(finding.value, Some(95));
    assert_eq!(finding.absolute, Band::High);
    // cli reaches into api and api never reaches back, so that pair is never scored.
    assert!(
        finding
            .locations
            .iter()
            .all(|l| l.file.starts_with("core/"))
    );
}

// The edit is "drop this import and move what needed it", so the import leads; each
// reference follows, so a diff adding a use of an already-imported name scopes it in.
#[test]
fn back_edge_points_at_the_import_first_then_every_reference() {
    let mut spec = pairs(&[(
        "core/core.jl",
        "include(\"../api/render.jl\")\ncore_a(x) = x\ncore_c(x) = render(x)\ncore_d(x) = render(x) + 1\n",
    )]);
    spec.push(api(&sum("core_a(x)", 20)));
    let finding = only(defaults(&spec, (85, 95)));
    let sites: Vec<_> = finding
        .locations
        .iter()
        .map(|l| (l.file.as_str(), l.line, l.unit.as_str()))
        .collect();
    assert_eq!(
        sites,
        [
            ("core/core.jl", 1, ""),
            ("core/core.jl", 3, "core_c"),
            ("core/core.jl", 4, "core_d"),
        ]
    );
}

// One import statement admits the edge once, however the language's query captures it, so
// the import leads the locations once.
#[test]
fn back_edge_lists_one_import_statement_once() {
    let checkout = format!(
        "from core.money import add_tax\n\n\ndef checkout(total):\n    return {}\n",
        vec!["add_tax(total, 0.1)"; 20].join(" + ")
    );
    let files = digest(&[
        (
            "python",
            "core/money.py",
            "from app.settings import currency\n\n\ndef add_tax(amount, rate):\n    return amount * rate\n\n\ndef price(amount):\n    return f\"{amount} {currency()}\"\n",
        ),
        (
            "python",
            "app/settings.py",
            "def currency():\n    return \"NZD\"\n",
        ),
        ("python", "app/checkout.py", checkout.as_str()),
    ]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    let fg = build_file_graph(&files, &table, &linkage);
    let reading = Reading {
        band: (85, 95),
        cut: 0.95,
        min_files: MIN_BACK_EDGE_PAIRS,
    };
    let finding = only(
        cluster_back_edge(&files, &fg, &table, &linkage, &reading, BACK_EDGE_MIN_MAJOR).findings,
    );
    let sites: Vec<_> = finding
        .locations
        .iter()
        .map(|l| (l.file.as_str(), l.line, l.unit.as_str()))
        .collect();
    assert_eq!(
        sites,
        [("core/money.py", 1, ""), ("core/money.py", 9, "price")]
    );
}

/// `backs` extra units in core, each naming one definition in api, against 20 the other way.
fn dominance(backs: usize) -> Vec<Finding> {
    let mut core = "include(\"../api/render.jl\")\ncore_a(x) = x\n".to_owned();
    for i in 1..=backs {
        let _ = writeln!(core, "core_b{i}(x) = render(x) + {i}");
    }
    let spec = vec![
        ("core/core.jl".to_owned(), core),
        api(&sum("core_a(x)", 20)),
    ];
    defaults(&spec, (85, 95))
}

// One stray reference against 20 is a clear violation; four is a pair coupling both ways,
// a cycle rather than a back edge.
#[test]
fn back_edge_dominance_falls_as_the_minority_direction_grows() {
    assert_eq!(only(dominance(1)).value, Some(95));
    assert_eq!(only(dominance(2)).value, Some(91));
    assert_eq!(dominance(4), [] as [deadhead_core::Finding; 0]);
}

// Five references one way and one the other is no settled direction. The pair is dropped
// before it is scored, not merely scored low: lowering the floor brings it back.
#[test]
fn back_edge_leaves_a_pair_with_no_established_grain_alone() {
    let mut spec = pairs(&[(
        "core/core.jl",
        "include(\"../api/render.jl\")\ncore_a(x) = x\ncore_c(x) = render(x)\n",
    )]);
    spec.push(api(&sum("core_a(x)", 5)));
    assert_eq!(defaults(&spec, (80, 95)), [] as [deadhead_core::Finding; 0]);
    let lowered = only(back_edge(&spec, (80, 95), 5, MIN_BACK_EDGE_PAIRS));
    assert_eq!(lowered.value, Some(83));
}

/// `n` directories chained, each neighbouring pair coupled both ways: `m{i}` names
/// `m{i-1}` 20 times and `m{i+1}` `i` times. Dominances run 95, 91, 87, 83, 80.
fn chain(n: usize) -> Vec<(String, String)> {
    let mut spec = Vec::new();
    let mut all = String::new();
    for i in 1..=n {
        let mut src = format!("t{i}(x) = x\n");
        if i > 1 {
            let _ = writeln!(src, "heavy{i}(x) = {}", sum(&format!("t{}(x)", i - 1), 20));
        }
        if i < n {
            let _ = writeln!(src, "back{i}(x) = {}", sum(&format!("t{}(x)", i + 1), i));
        }
        spec.push((format!("m{i}/f{i}.jl"), src));
        let _ = writeln!(all, "include(\"m{i}/f{i}.jl\")");
    }
    spec.push(("all.jl".to_owned(), all));
    spec
}

// Three bidirectional pairs sit under the default floor of five, so the percentile is
// withheld; lowering the floor lets the corpus-relative half read a corpus this size.
#[test]
fn back_edge_takes_its_pair_floor_from_the_caller() {
    let spec = chain(4);
    // An unreachable band isolates the corpus-relative half, so only the floor decides.
    assert_eq!(
        defaults(&spec, (200, 300)),
        [] as [deadhead_core::Finding; 0]
    );
    let lowered = only(back_edge(&spec, (200, 300), BACK_EDGE_MIN_MAJOR, 3));
    assert_eq!(lowered.value, Some(95));
    assert_eq!(lowered.percentile, Some(1.0));
}

// The worst pair in a corpus of five still reads as an outlier against its own
// distribution, the trap the absolute band alone leaves open.
#[test]
fn back_edge_fires_on_the_corpus_percentile_alone() {
    let finding = only(defaults(&chain(6), (200, 300)));
    assert_eq!(finding.value, Some(95));
    assert_eq!(finding.percentile, Some(1.0));
    assert_eq!(finding.absolute, Band::Ok);
}

// Deliberate callbacks point backwards on purpose. The answer is a suppression, and the
// finding stays in the count rather than vanishing.
#[test]
fn back_edge_is_suppressible_inline() {
    let dir = tempfile::TempDir::new().unwrap();
    fs::create_dir_all(dir.path().join("core")).unwrap();
    fs::create_dir_all(dir.path().join("api")).unwrap();
    let (api_path, api_src) = api(&sum("core_a(x)", 20));
    fs::write(dir.path().join(api_path), api_src).unwrap();
    fs::write(
        dir.path().join("core/core.jl"),
        "# deadhead-ignore: back_edge\ninclude(\"../api/render.jl\")\ncore_a(x) = x\ncore_c(x) = render(x)\n",
    )
    .unwrap();
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(Config::default()),
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.path().to_owned()])
        }
    };
    let found = analyze(&req, &Registry::new()).unwrap().findings;
    let edges: Vec<_> = found.iter().filter(|f| f.metric == "back_edge").collect();
    assert_eq!(edges.len(), 1, "{found:?}");
    assert!(edges[0].suppressed);
}

/// `n` minority file edges, each core file naming one definition in api, against 20
/// references per file the other way: dominance 95 whatever `n` is.
fn spread(n: usize) -> Vec<Finding> {
    let mut spec = Vec::new();
    let mut includes = String::new();
    let mut heavy = Vec::new();
    for i in 1..=n {
        spec.push((
            format!("core/c{i}.jl"),
            format!("t{i}(x) = x\nback{i}(x) = api_helper(x)\n"),
        ));
        heavy.push(sum(&format!("t{i}(x)"), 20));
        let _ = writeln!(includes, "include(\"core/c{i}.jl\")");
    }
    spec.push((
        "api/a.jl".to_owned(),
        format!("api_helper(y) = y\nusea(x) = {}\n", heavy.join(" + ")),
    ));
    includes.push_str("include(\"api/a.jl\")\n");
    spec.push(("all.jl".to_owned(), includes));
    defaults(&spec, (85, 95))
}

// At the cap the pair names a bounded edit and gates; one edge wider and the same
// observation is reported at every edge without entering the error floor.
#[test]
fn a_wide_minority_side_reports_without_gating() {
    let narrow = spread(BACK_EDGE_EDGE_CAP);
    assert_eq!(narrow.len(), BACK_EDGE_EDGE_CAP);
    assert!(narrow.iter().all(|f| f.absolute == Band::High));
    assert!(narrow.iter().all(|f| f.value == Some(95)));

    let wide = spread(BACK_EDGE_EDGE_CAP + 1);
    assert_eq!(wide.len(), BACK_EDGE_EDGE_CAP + 1);
    assert!(wide.iter().all(|f| f.absolute == Band::Warn));
    assert!(wide.iter().all(|f| f.value == Some(95)));
    // Every minority edge is still named; the finding is demoted, never dropped.
    let mut anchors: Vec<_> = wide.iter().map(|f| &f.locations[0].file).collect();
    anchors.sort();
    anchors.dedup();
    assert_eq!(anchors.len(), BACK_EDGE_EDGE_CAP + 1);
}

// Everything in one directory contracts to one node, and file-to-file bidirectionality is
// ordinary.
#[test]
fn a_shallow_tree_has_no_directory_pairs_to_score() {
    let spec = pairs(&[
        (
            "core.jl",
            "include(\"render.jl\")\ncore_a(x) = x\ncore_c(x) = render(x)\n",
        ),
        (
            "render.jl",
            &format!(
                "include(\"core.jl\")\nrender(y) = y\nusec(x) = {}\n",
                sum("core_a(x)", 20)
            ),
        ),
    ]);
    assert_eq!(defaults(&spec, (85, 95)), [] as [deadhead_core::Finding; 0]);
}
