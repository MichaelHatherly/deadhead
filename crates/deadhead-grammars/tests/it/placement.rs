//! `:misplaced` over inline corpora. Ports Dendro.jl's `test/placement.jl`.

use crate::support::digests;

use std::fs;

use deadhead_core::{
    AnalyzeRequest, Config, ConfigChoice, Finding, IgnoreSet, MIN_MISPLACED_FILES,
    MIN_MISPLACED_REFS, Partition, Reading, build_corpus_graph, cluster_misplaced, corpus_symbols,
    resolve_linkage, test_files,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use digests::digest;
use tempfile::TempDir;

fn misplaced(spec: &[(&str, &str, &str)], min_refs: f64) -> Vec<Finding> {
    let files = digest(spec);
    let table = corpus_symbols(&files);
    let graph = build_corpus_graph(&files, &table, &resolve_linkage(&files, &table));
    let reading = Reading {
        band: (60, 80),
        cut: 0.95,
        min_files: MIN_MISPLACED_FILES,
    };
    let tests = test_files(
        files.iter().map(|f| (f.language(), f.path())),
        &[],
        &IgnoreSet::default(),
    );
    let part = Partition {
        files: &files,
        tests: &tests,
        graph: &graph,
        comm: &graph.communities(),
    };
    cluster_misplaced(&part, &table, &reading, min_refs).findings
}

const MOD: (&str, &str, &str) = ("julia", "mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n");
const B: (&str, &str, &str) = ("julia", "b.jl", "baz() = qux()\nqux() = baz()\n");

// `stray` in a.jl references only b.jl's functions, so it couples entirely to b.jl and its
// community is b.jl's: flagged, with b.jl as the suggested home. `foo`/`bar` and
// `baz`/`qux` each couple within their own file and are left alone.
#[test]
fn misplaced_flags_a_unit_coupled_to_another_file() {
    let a = (
        "julia",
        "a.jl",
        "foo() = bar()\nbar() = foo()\nstray() = baz() + qux() + baz()\n",
    );
    let findings = misplaced(&[MOD, a, B], 2.0);
    assert_eq!(findings.len(), 1, "{findings:?}");
    let f = &findings[0];
    assert_eq!(f.metric, "misplaced");
    assert_eq!(
        (f.locations[0].file.as_str(), f.locations[0].line),
        ("a.jl", 3)
    );
    assert_eq!(f.value, Some(100));

    // The suggested home is a file. The unit there the source reaches for most is evidence,
    // so it sits in the label and a shift between `baz` and `qux` never moves the gate key.
    let home = &f.locations[1];
    assert_eq!(home.file, "b.jl");
    assert_eq!(home.unit, "");
    assert!(
        ["most referenced: baz", "most referenced: qux"].contains(&home.label.as_str()),
        "{home:?}"
    );
}

#[test]
fn misplaced_respects_deadhead_ignore_file() {
    let a = (
        "julia",
        "a.jl",
        "# deadhead-ignore-file: misplaced\nfoo() = bar()\nbar() = foo()\nstray() = baz() + qux() + baz()\n",
    );
    let findings = misplaced(&[MOD, a, B], 2.0);
    assert_eq!(findings.len(), 1);
    assert!(findings[0].suppressed);
}

// Five files, but only `leaner` scores: three references home, three to b.jl, an envy of
// 50 below the band. It is the sole entry in the scored distribution, so the percentile
// stays silent; the corpus file count alone is not enough.
#[test]
fn misplaced_does_not_fire_on_a_thin_candidate_set() {
    let a = (
        "julia",
        "a.jl",
        "home() = 1\nleaner() = home() + home() + home() + baz() + qux() + baz()\n",
    );
    let c = ("julia", "c.jl", "c1() = 1\n");
    let d = ("julia", "d.jl", "d1() = 1\n");
    assert_eq!(
        misplaced(&[MOD, a, B, c, d], MIN_MISPLACED_REFS),
        [] as [deadhead_core::Finding; 0]
    );
}

// `stray` leans on b.jl's `low1`/`low2`/`low3` and touches g.jl's `wide` once. Whether `wide`
// reads as cross-cutting decides whether that reference dilutes the envy from 100 to 75,
// and that call turns on the units that can see `wide`, not on unrelated source alongside.
#[test]
fn misplaced_scores_a_unit_the_same_whatever_else_the_corpus_holds() {
    let modsrc = ["a", "b", "c", "d", "e", "g"]
        .map(|f| format!("include(\"{f}.jl\")\n"))
        .concat();
    let mut spec = vec![
        ("julia", "mod.jl".to_owned(), modsrc),
        (
            "julia",
            "a.jl".into(),
            "stray() = low1() + low2() + low3() + wide()\n".into(),
        ),
        (
            "julia",
            "b.jl".into(),
            "low1() = 1\nlow2() = 2\nlow3() = 3\n".into(),
        ),
        ("julia", "c.jl".into(), "c1() = wide()\n".into()),
        ("julia", "d.jl".into(), "d1() = wide()\n".into()),
        ("julia", "e.jl".into(), "e1() = wide()\n".into()),
        ("julia", "g.jl".into(), "wide() = 3\n".into()),
    ];
    let verdict = |spec: &[(&str, String, String)]| -> Vec<(String, usize, Option<i64>)> {
        let borrowed: Vec<_> = spec
            .iter()
            .map(|(l, p, s)| (*l, p.as_str(), s.as_str()))
            .collect();
        misplaced(&borrowed, MIN_MISPLACED_REFS)
            .into_iter()
            .map(|f| (f.locations[0].file.clone(), f.locations[0].line, f.value))
            .collect()
    };
    let alone = verdict(&spec);
    assert_eq!(alone, [("a.jl".to_owned(), 1, Some(100))]);
    // Unrelated source: no include ties it to the module above.
    for i in 1..=60 {
        spec.push((
            "julia",
            format!("pad{i}.jl"),
            format!("pad{i}a() = {i}\npad{i}b() = pad{i}a()\n"),
        ));
    }
    assert_eq!(verdict(&spec), alone);
}

// `mix` references its own file's `helper` twice and b.jl's `ext` once: mostly home.
#[test]
fn misplaced_leaves_a_well_placed_unit_alone() {
    let a = (
        "julia",
        "a.jl",
        "helper(x) = x\nmix() = helper(helper(ext()))\n",
    );
    let b = ("julia", "b.jl", "ext() = 1\nother() = ext()\n");
    assert_eq!(
        misplaced(&[MOD, a, b], 1.0),
        [] as [deadhead_core::Finding; 0]
    );
}

// A test couples to the code it exercises and to the helpers it calls, and neither is where
// it belongs: the layout convention places it. `stray` is flagged from `src/`, and the same
// unit under Julia's `test/` is not scored at all.
#[test]
fn misplaced_never_scores_a_unit_in_a_test_file() {
    let flagged = |dir: &str| {
        let m = format!("include(\"{dir}/a.jl\")\ninclude(\"b.jl\")\n");
        let path = format!("{dir}/a.jl");
        let a = "foo() = bar()\nbar() = foo()\nstray() = baz() + qux() + baz()\n";
        let spec = [
            ("julia", "mod.jl", m.as_str()),
            ("julia", path.as_str(), a),
            B,
        ];
        misplaced(&spec, 2.0)
            .iter()
            .map(|f| f.locations[0].unit.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(flagged("src"), ["stray"]);
    assert_eq!(flagged("test"), [] as [std::string::String; 0]);
}

// A scan reads a file's path below its root: a `test` directory the repository sits in says
// nothing about the files inside it.
#[test]
fn misplaced_reads_test_paths_below_the_scan_root() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("test").join("repo");
    fs::create_dir_all(&root).unwrap();
    for (name, src) in [
        ("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
        (
            "a.jl",
            "foo() = bar()\nbar() = foo()\nstray() = baz() + qux() + quux()\n",
        ),
        ("b.jl", "baz() = qux()\nqux() = quux()\nquux() = baz()\n"),
    ] {
        fs::write(root.join(name), src).unwrap();
    }
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(Config::default()),
        scripts: Some(LuaHost::builtin()),
        ..AnalyzeRequest::new(vec![root])
    };
    let found = deadhead_core::analyze(&req, &Registry::new())
        .unwrap()
        .findings;
    let misplaced: Vec<_> = found
        .iter()
        .filter(|f| f.metric == "misplaced")
        .map(|f| f.locations[0].unit.as_str())
        .collect();
    assert_eq!(misplaced, ["stray"]);
}

// A unit naming one definition in another file three times depends on that file once, so it
// carries one definition's worth of mass, under the floor.
// The unit sits in z.jl so that its two-unit community, tied between the files, anchors in
// b.jl: only the mass floor stands between it and a finding.
#[test]
fn misplaced_counts_a_definition_named_repeatedly_once() {
    let module = ("julia", "mod.jl", "include(\"b.jl\")\ninclude(\"z.jl\")\n");
    let z = (
        "julia",
        "z.jl",
        "foo() = bar()\nbar() = foo()\nstray() = baz() + baz() + baz()\n",
    );
    assert_eq!(
        misplaced(&[module, B, z], MIN_MISPLACED_REFS),
        [] as [Finding; 0]
    );
}

// Three different definitions in one other file still make a unit misplaced.
#[test]
fn misplaced_flags_a_unit_naming_three_definitions_in_another_file() {
    let a = (
        "julia",
        "a.jl",
        "foo() = bar()\nbar() = foo()\nstray() = baz() + qux() + quux()\n",
    );
    let b = (
        "julia",
        "b.jl",
        "baz() = qux()\nqux() = quux()\nquux() = baz()\n",
    );
    let findings = misplaced(&[MOD, a, b], MIN_MISPLACED_REFS);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].locations[0].unit, "stray");
}

// Rendering a widget three times composes it once: the layout around it is not drawn into
// the widget's file. The widget's path sorts first, so the tied community anchors there.
#[test]
fn misplaced_leaves_a_component_rendering_one_widget_repeatedly() {
    let widget = (
        "typescript",
        "icon-button.tsx",
        "export function IconButton() {\n  return <button />;\n}\n",
    );
    let header = (
        "typescript",
        "layout/header.tsx",
        "import { IconButton } from \"../icon-button\";\n\
         export function Header() {\n  return (\n    <div>\n      <IconButton />\n      \
         <IconButton />\n      <IconButton />\n    </div>\n  );\n}\n",
    );
    assert_eq!(
        misplaced(&[widget, header], MIN_MISPLACED_REFS),
        [] as [Finding; 0]
    );
}

const STRAY: (&str, &str, &str) = (
    "julia",
    "z.jl",
    "foo() = bar()\nbar() = foo()\nstray() = baz() + qux() + quux()\n",
);
const PROVIDER: (&str, &str, &str) = (
    "julia",
    "b.jl",
    "baz() = qux()\nqux() = quux()\nquux() = baz()\n",
);

/// `stray` names three definitions in `b.jl`, which `c.jl` and `d.jl` use too. Its own file
/// sorts after `b.jl`, so the community they tie in anchors in `b.jl`.
fn provider_corpus<'a>(
    includes: &'a str,
    others: &[(&'a str, &'a str, &'a str)],
) -> Vec<(&'a str, &'a str, &'a str)> {
    let mut spec = vec![("julia", "mod.jl", includes), STRAY, PROVIDER];
    spec.push(("julia", "c.jl", "c_user() = baz()\n"));
    spec.push(("julia", "d.jl", "d_user() = qux()\n"));
    spec.extend_from_slice(others);
    spec
}

// A file more files use than the unit's own is a provider: using it is what it is for, so
// the unit does not belong there.
#[test]
fn misplaced_leaves_a_unit_using_a_file_more_widely_used_than_its_own() {
    let includes = "include(\"z.jl\")\ninclude(\"b.jl\")\ninclude(\"c.jl\")\ninclude(\"d.jl\")\n";
    let findings = misplaced(&provider_corpus(includes, &[]), MIN_MISPLACED_REFS);
    assert_eq!(findings, [] as [Finding; 0]);
}

#[test]
fn misplaced_flags_a_unit_whose_own_file_is_used_as_widely() {
    let includes = "include(\"z.jl\")\ninclude(\"b.jl\")\ninclude(\"c.jl\")\ninclude(\"d.jl\")\n\
                    include(\"e.jl\")\ninclude(\"f.jl\")\n";
    let others = [
        ("julia", "e.jl", "e_user() = foo()\n"),
        ("julia", "f.jl", "f_user() = bar()\n"),
    ];
    let findings = misplaced(&provider_corpus(includes, &others), MIN_MISPLACED_REFS);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].locations[0].unit, "stray");
}
