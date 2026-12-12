//! `:incoherent_package` over inline corpora. Ports Dendro.jl's `test/incoherent_package.jl`;
//! the determinism item lives with the others in `parallel.rs`.

use crate::support::digests;

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use deadhead_core::{
    AnalyzeRequest, Band, Config, ConfigChoice, ConfigSources, Finding, FindingKind, IgnoreSet,
    MIN_INCOHERENT_DIRS, Reading, analyze, build_corpus_graph, cluster_incoherent_packages,
    corpus_symbols, resolve_linkage, test_files,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use digests::digest;
use tempfile::TempDir;

fn incoherent(spec: &[(&str, &str)]) -> Vec<Finding> {
    let spec: Vec<_> = spec.iter().map(|&(p, s)| ("julia", p, s)).collect();
    let files = digest(&spec);
    let table = corpus_symbols(&files);
    let graph = build_corpus_graph(&files, &table, &resolve_linkage(&files, &table));
    let reading = Reading {
        band: Config::default().relational().incoherent_package,
        cut: 0.95,
        min_files: MIN_INCOHERENT_DIRS,
    };
    let tests = test_files(
        files.iter().map(|f| (f.language(), f.path())),
        &[],
        &IgnoreSet::default(),
    );
    cluster_incoherent_packages(&files, &tests, &graph, &graph.communities(), &reading).findings
}

const MOD: &str = "include(\"pkg/one.jl\")\ninclude(\"pkg/two.jl\")\ninclude(\"pkg/three.jl\")\n\
include(\"a/a.jl\")\ninclude(\"b/b.jl\")\ninclude(\"c/c.jl\")\n";
const A: (&str, &str) = ("a/a.jl", "ay() = az()\naz() = ay()\n");
const B: (&str, &str) = ("b/b.jl", "by() = bz()\nbz() = by()\n");
const C: (&str, &str) = ("c/c.jl", "cy() = cz()\ncz() = cy()\n");

// Each of pkg/'s three units couples to a different other directory, so every one of them
// lands in a community anchored outside pkg/: the layout disagrees with the coupling for the
// whole directory.
#[test]
fn incoherent_package_flags_a_directory_whose_files_each_belong_elsewhere() {
    let found = incoherent(&[
        ("mod.jl", MOD),
        ("pkg/one.jl", "p1() = ay() + az()\n"),
        ("pkg/two.jl", "p2() = by() + bz()\n"),
        ("pkg/three.jl", "p3() = cy() + cz()\n"),
        A,
        B,
        C,
    ]);
    assert_eq!(found.len(), 1, "{found:?}");
    let f = &found[0];
    assert_eq!(f.metric, "incoherent_package");
    assert_eq!(f.kind, FindingKind::Scalar);
    // All three units belong elsewhere.
    assert_eq!(f.value, Some(100));
    assert_eq!(f.absolute, Band::High);
    // Fewer directories than the percentile floor, so only the absolute band fires.
    assert_eq!(f.percentile, None);
    // A source unit then the target it belongs with, one pair per elsewhere-anchored
    // community, the pairs in path then line order.
    let sites: Vec<_> = f
        .locations
        .iter()
        .map(|l| (l.file.as_str(), l.unit.as_str()))
        .collect();
    assert_eq!(
        sites,
        [
            ("pkg/one.jl", "p1"),
            ("a/a.jl", "ay"),
            ("pkg/three.jl", "p3"),
            ("c/c.jl", "cy"),
            ("pkg/two.jl", "p2"),
            ("b/b.jl", "by"),
        ]
    );
}

// pkg/'s units reference each other across its files, so they settle into one community
// anchored in pkg/ despite the single call out to a/.
#[test]
fn incoherent_package_leaves_a_cohesive_directory_alone() {
    let found = incoherent(&[
        (
            "mod.jl",
            "include(\"pkg/one.jl\")\ninclude(\"pkg/two.jl\")\ninclude(\"pkg/three.jl\")\n\
             include(\"a/a.jl\")\n",
        ),
        ("pkg/one.jl", "p1() = p2() + p3()\n"),
        ("pkg/two.jl", "p2() = p3() + ay()\n"),
        ("pkg/three.jl", "p3() = p1()\n"),
        A,
    ]);
    assert!(found.is_empty(), "{found:?}");
}

// pkg/ holds two units, both belonging elsewhere. A percentage over that few units reads as
// 0, 50 or 100 whatever the code does, so the directory is not scored.
#[test]
fn incoherent_package_skips_a_directory_below_the_unit_floor() {
    let found = incoherent(&[
        (
            "mod.jl",
            "include(\"pkg/one.jl\")\ninclude(\"pkg/two.jl\")\ninclude(\"a/a.jl\")\n\
             include(\"b/b.jl\")\n",
        ),
        ("pkg/one.jl", "p1() = ay() + az()\n"),
        ("pkg/two.jl", "p2() = by() + bz()\n"),
        A,
        B,
    ]);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn incoherent_package_respects_deadhead_ignore_file() {
    let found = incoherent(&[
        ("mod.jl", MOD),
        (
            "pkg/one.jl",
            "# deadhead-ignore-file: incoherent_package\np1() = ay() + az()\n",
        ),
        ("pkg/two.jl", "p2() = by() + bz()\n"),
        ("pkg/three.jl", "p3() = cy() + cz()\n"),
        A,
        B,
        C,
    ]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].suppressed);
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn hits(dir: &Path, config: ConfigChoice) -> Vec<Finding> {
    let req = AnalyzeRequest {
        config,
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.to_owned()])
        }
    };
    let found = analyze(&req, &Registry::new()).unwrap().findings;
    found
        .iter()
        .filter(|f| f.metric == "incoherent_package")
        .cloned()
        .collect()
}

#[test]
fn incoherent_package_runs_only_when_the_config_enables_it() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("src");
    let mut includes = String::new();
    for (d, u) in [("a", "ay"), ("b", "by"), ("c", "cy")] {
        write(
            &root.join(d).join(format!("{d}.jl")),
            &format!("{u}() = {u}2()\n{u}2() = {u}()\n"),
        );
    }
    for (i, u) in ["ay", "by", "cy"].iter().enumerate() {
        let i = i + 1;
        write(
            &root.join("pkg").join(format!("p{i}.jl")),
            &format!("p{i}() = {u}() + {u}2()\n"),
        );
        let _ = writeln!(includes, "include(\"pkg/p{i}.jl\")");
    }
    for d in ["a", "b", "c"] {
        let _ = writeln!(includes, "include(\"{d}/{d}.jl\")");
    }
    write(&root.join("mod.jl"), &includes);

    assert_eq!(
        hits(&root, ConfigChoice::Given(Config::default())),
        [] as [deadhead_core::Finding; 0]
    );

    let toml = dir.path().join("on.toml");
    write(&toml, "[rules]\nincoherent_package = true\n");
    let on = ConfigChoice::Discover(ConfigSources {
        explicit: Some(toml),
        ..ConfigSources::default()
    });
    let found = hits(&root, on);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].value, Some(100));
}

// A directory of tests couples to the directories it exercises, so its units are not scored:
// the same three units flag `pkg/` and leave Julia's `test/` alone.
#[test]
fn incoherent_package_never_scores_a_unit_in_a_test_file() {
    let flagged = |dir: &str| {
        let m = MOD.replace("pkg/", &format!("{dir}/"));
        let paths = ["one", "two", "three"].map(|f| format!("{dir}/{f}.jl"));
        incoherent(&[
            ("mod.jl", m.as_str()),
            (paths[0].as_str(), "p1() = ay() + az()\n"),
            (paths[1].as_str(), "p2() = by() + bz()\n"),
            (paths[2].as_str(), "p3() = cy() + cz()\n"),
            A,
            B,
            C,
        ])
        .len()
    };
    assert_eq!(flagged("pkg"), 1);
    assert_eq!(flagged("test"), 0);
}
