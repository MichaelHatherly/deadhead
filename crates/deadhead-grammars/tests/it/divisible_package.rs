//! `:divisible_package` over constructed layouts. Ports Dendro.jl's
//! `test/divisible_package.jl`.

use crate::support::digests;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use deadhead_core::{
    AnalyzeRequest, Band, ChildGraph, Config, ConfigChoice, ConfigSources, FileDigest, FileGraph,
    Finding, FindingKind, MIN_DIVISIBLE_DIRS, Reading, analyze, build_file_graph, child_graph,
    cluster_divisible_packages, corpus_symbols, movable_children, read_divisible, resolve_linkage,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use digests::digest;
use tempfile::TempDir;

/// How [`layout`] builds a directory: groups of files referencing only their own group,
/// optionally `cross` references per file into the other groups, `isolated` files
/// referencing nothing, `loose` files referencing everything indiscriminately, and a `hub`
/// utility every file calls. With `nest` each unit sits in its own subdirectory.
#[derive(Default)]
struct Layout {
    sizes: Vec<usize>,
    cross: usize,
    isolated: usize,
    loose: usize,
    hub: bool,
    nest: bool,
}

/// Julia's 1-based `mod1(k, n)`.
fn mod1(k: usize, n: usize) -> usize {
    (k - 1) % n + 1
}

/// The `(path, source)` pairs of a layout under `dir`, preceded by the `entry` file
/// including them all.
fn layout(dir: &str, spec: &Layout, entry: &str) -> Vec<(String, String)> {
    let names: Vec<Vec<String>> = spec
        .sizes
        .iter()
        .enumerate()
        .map(|(g, &n)| (1..=n).map(|u| format!("g{}u{u}", g + 1)).collect())
        .collect();
    let body = |name: &str, calls: &[String]| {
        let mut s = format!("{name}_f(x) = x");
        for c in calls {
            let _ = write!(s, " + {c}_f(x)");
        }
        s + "\n"
    };
    let place = |name: &str| {
        if spec.nest {
            format!("{dir}/{name}/impl.jl")
        } else {
            format!("{dir}/{name}.jl")
        }
    };
    let mut sources = Vec::new();
    for (g, group) in names.iter().enumerate() {
        for (u, me) in group.iter().enumerate() {
            let mut calls: Vec<String> = group.iter().filter(|v| *v != me).cloned().collect();
            let others: Vec<usize> = (0..names.len()).filter(|&x| x != g).collect();
            for k in 1..=spec.cross {
                if others.is_empty() {
                    break;
                }
                let og = others[mod1(k, others.len()) - 1];
                calls.push(names[og][mod1(u + 1 + k, names[og].len()) - 1].clone());
            }
            if spec.hub {
                calls.push("util".to_owned());
            }
            sources.push((place(me), body(me, &calls)));
        }
    }
    for i in 1..=spec.isolated {
        let name = format!("solo{i}");
        sources.push((place(&name), body(&name, &[])));
    }
    let loose: Vec<String> = (1..=spec.loose).map(|i| format!("misc{i}")).collect();
    let pool: Vec<String> = names.iter().flatten().chain(&loose).cloned().collect();
    for (i, me) in loose.iter().enumerate() {
        let i = i + 1;
        let calls: Vec<String> = (1..=3)
            .map(|j| pool[mod1(3 * i + j, pool.len()) - 1].clone())
            .filter(|c| c != me)
            .collect();
        sources.push((place(me), body(me, &calls)));
    }
    if spec.hub {
        sources.push((place("util"), body("util", &[])));
    }
    let mut includes = String::new();
    for (p, _) in &sources {
        let _ = writeln!(includes, "include(\"{p}\")");
    }
    let mut out = vec![(entry.to_owned(), includes)];
    out.extend(sources);
    out
}

/// The digested corpus, its paths and its file graph.
fn corpus(sources: &[(String, String)]) -> (Vec<FileDigest>, Vec<String>, FileGraph) {
    let spec: Vec<_> = sources
        .iter()
        .map(|(p, s)| ("julia", p.as_str(), s.as_str()))
        .collect();
    let files = digest(&spec);
    let table = corpus_symbols(&files);
    let fg = build_file_graph(&files, &table, &resolve_linkage(&files, &table));
    let paths = sources.iter().map(|(p, _)| p.clone()).collect();
    (files, paths, fg)
}

fn reading(band: (usize, usize), min_files: usize) -> Reading {
    Reading {
        band,
        cut: 0.95,
        min_files,
    }
}

fn default_band() -> (usize, usize) {
    Config::default().relational().divisible_package
}

fn divisible(spec: &Layout) -> Vec<Finding> {
    let (files, _, fg) = corpus(&layout("pkg", spec, "mod.jl"));
    cluster_divisible_packages(&files, &fg, &reading(default_band(), MIN_DIVISIBLE_DIRS)).findings
}

fn only(found: Vec<Finding>) -> Finding {
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

fn labelled(f: &Finding) -> Vec<(&str, &str)> {
    f.locations
        .iter()
        .map(|l| (l.file.as_str(), l.label.as_str()))
        .collect()
}

fn sizes(sizes: &[usize]) -> Layout {
    Layout {
        sizes: sizes.to_vec(),
        ..Layout::default()
    }
}

// Three groups of eight files, each group referencing only itself. Nothing crosses between
// them, so each group is a subdirectory waiting to be made.
#[test]
fn divisible_package_proposes_a_folder_per_cohesive_group() {
    let f = only(divisible(&sizes(&[8, 8, 8])));
    assert_eq!(f.metric, "divisible_package");
    assert_eq!(f.kind, FindingKind::Scalar);
    assert_eq!(f.value, Some(100));
    assert_eq!(f.absolute, Band::High);
    // One scored directory, too few to rank against, so only the absolute band fires.
    assert_eq!(f.percentile, None);
    assert_eq!(
        labelled(&f),
        [
            ("pkg/g1u1.jl", "pkg, 24 of 24 children placed"),
            ("pkg/g1u1.jl", "8 children, 100% internal"),
            ("pkg/g2u1.jl", "8 children, 100% internal"),
            ("pkg/g3u1.jl", "8 children, 100% internal"),
        ]
    );
}

// Each unit in its own subdirectory: pkg/ holds fifteen directories and no loose files. A
// child directory is one node with everything under it contracted in, so the proposal
// groups directories rather than files.
#[test]
fn divisible_package_groups_sibling_directories_under_new_parents() {
    let f = only(divisible(&Layout {
        nest: true,
        ..sizes(&[5, 5, 5])
    }));
    assert_eq!(f.value, Some(100));
    assert_eq!(
        labelled(&f),
        [
            ("pkg/g1u1/impl.jl", "pkg, 15 of 15 children placed"),
            ("pkg/g1u1/impl.jl", "5 children, 100% internal"),
            ("pkg/g2u1/impl.jl", "5 children, 100% internal"),
            ("pkg/g3u1/impl.jl", "5 children, 100% internal"),
        ]
    );
}

// One cohesive group of eight beside twelve files referencing everything indiscriminately.
// The folder comes out and the miscellaneous files stay where they are.
#[test]
fn divisible_package_extracts_one_group_and_leaves_the_rest_loose() {
    let f = only(divisible(&Layout {
        loose: 12,
        ..sizes(&[8])
    }));
    assert_eq!(f.absolute, Band::Warn);
    // One folder proposed; the other candidate group is too entangled to clear the bar.
    assert_eq!(f.locations.len(), 2);
    assert_eq!(f.locations[0].label, "pkg, 8 of 20 children placed");
    assert_eq!(f.locations[1].label, "8 children, 81% internal");
}

// The same three groups with four cross-references per file: no group clears the bar.
#[test]
fn divisible_package_stays_silent_on_an_entangled_directory() {
    let spec = Layout {
        cross: 4,
        ..sizes(&[8, 8, 8])
    };
    assert_eq!(divisible(&spec), [] as [deadhead_core::Finding; 0]);
    let (_, paths, fg) = corpus(&layout("pkg", &spec, "mod.jl"));
    let reading = read_divisible(&paths, &fg, "pkg").unwrap();
    let warn = f64::from(u32::try_from(default_band().0).unwrap());
    assert!((100.0 * reading.candidates[0].ratio).round() < warn);
}

/// Whether `spec` is a directory the question does not apply to.
fn abstains(spec: &Layout) -> bool {
    let (_, paths, fg) = corpus(&layout("pkg", spec, "mod.jl"));
    divisible(spec).is_empty() && read_divisible(&paths, &fg, "pkg").is_none()
}

// Eight independent families of three split perfectly, but a folder per three files is not
// a layout anybody wants, so the size floor decides it before the ratio is read.
#[test]
fn divisible_package_stays_silent_when_no_group_is_large_enough_to_be_a_folder() {
    assert!(abstains(&sizes(&[3; 8])));
}

// Twenty files that all reference each other: a folder holding the whole directory is a
// rename rather than a split.
#[test]
fn divisible_package_stays_silent_on_one_cohesive_module() {
    assert!(abstains(&sizes(&[20])));
}

// Three clean groups buried in fifteen files that reference nothing. Nothing syntactic
// tells an independent file from a missed reference, so the directory is not scored.
#[test]
fn divisible_package_abstains_when_most_children_carry_no_reference() {
    assert!(abstains(&Layout {
        isolated: 15,
        ..sizes(&[8, 8, 8])
    }));
}

// Two clean groups of five, eleven children in all: small enough to read at a glance.
#[test]
fn divisible_package_does_not_ask_the_question_of_a_small_directory() {
    let spec = Layout {
        hub: true,
        ..sizes(&[5, 5])
    };
    let (_, paths, fg) = corpus(&layout("pkg", &spec, "mod.jl"));
    assert_eq!(child_graph(&paths, &fg, "pkg").names.len(), 11);
    assert!(abstains(&spec));
}

// Three groups of eight plus one utility every file calls. Dropped, the utility leaves the
// three groups reading cleanly and stays at the top level.
#[test]
fn divisible_package_leaves_a_child_every_sibling_reaches_for_out_of_every_folder() {
    let f = only(divisible(&Layout {
        hub: true,
        ..sizes(&[8, 8, 8])
    }));
    assert_eq!(f.value, Some(100));
    assert_eq!(f.locations[0].label, "pkg, 24 of 25 children placed");
    assert_eq!(f.locations.len(), 4);
}

// A child most of the directory reaches for is cross-cutting coupling rather than a
// subsystem, and a file naming its own directory cannot move into a subdirectory of it.
#[test]
fn divisible_package_drops_a_child_no_folder_could_hold() {
    let names = [
        "a.rs",
        "b.rs",
        "c.rs",
        "d.rs",
        "e.rs",
        "lib.rs",
        "shared.rs",
    ];
    let mut adj = vec![BTreeMap::new(); names.len()];
    let mut link = |i: usize, j: usize| {
        adj[i].insert(j, 1.0);
        adj[j].insert(i, 1.0);
    };
    link(0, 1);
    link(2, 3);
    link(0, 5);
    for i in 0..5 {
        link(i, 6);
    }
    let cg = ChildGraph {
        names: names.iter().map(|&n| n.to_owned()).collect(),
        files: (0..names.len()).map(|i| vec![i]).collect(),
        adj,
    };
    let (keep, sub) = movable_children(&cg);
    // `shared.rs` is reached by five of the six others and `lib.rs` names the directory.
    let kept: Vec<_> = keep.iter().map(|&i| names[i]).collect();
    assert_eq!(kept, ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"]);
    // Only the edges between the children that stay, so `e.rs` is left with nothing.
    let expect: Vec<BTreeMap<usize, f64>> = vec![
        BTreeMap::from([(1, 1.0)]),
        BTreeMap::from([(0, 1.0)]),
        BTreeMap::from([(3, 1.0)]),
        BTreeMap::from([(2, 1.0)]),
        BTreeMap::new(),
    ];
    assert_eq!(sub, expect);
}

// Five entangled directories and one clean one, the band out of reach: the clean directory
// stands out against its own corpus, and with no group reaching the warn edge it carries the
// directory alone.
#[test]
fn divisible_package_fires_on_the_corpus_rank_alone_with_no_proposal() {
    let mut sources = Vec::new();
    for i in 1..=5 {
        let spec = Layout {
            cross: 4,
            ..sizes(&[8, 8, 8])
        };
        sources.extend(layout(&format!("pkg{i}"), &spec, &format!("mod{i}.jl")));
    }
    sources.extend(layout("clean", &sizes(&[8, 8, 8]), "mod6.jl"));
    let (files, _, fg) = corpus(&sources);
    let f = only(cluster_divisible_packages(&files, &fg, &reading((101, 102), 6)).findings);
    assert_eq!(f.absolute, Band::Ok);
    assert_eq!(f.percentile, Some(1.0));
    assert_eq!(f.value, Some(100));
    assert_eq!(f.locations.len(), 1);
    assert_eq!(f.locations[0].label, "clean, 0 of 24 children placed");
}

// The directive sits on the anchor file, the site the finding reports the directory at.
#[test]
fn divisible_package_marks_a_suppressed_directory_rather_than_dropping_it() {
    let mut sources = layout("pkg", &sizes(&[8, 8, 8]), "mod.jl");
    let anchor = sources
        .iter_mut()
        .find(|(p, _)| p == "pkg/g1u1.jl")
        .unwrap();
    anchor
        .1
        .insert_str(0, "# deadhead-ignore-file: divisible_package\n");
    let (files, _, fg) = corpus(&sources);
    let f = only(
        cluster_divisible_packages(&files, &fg, &reading(default_band(), MIN_DIVISIBLE_DIRS))
            .findings,
    );
    assert!(f.suppressed);
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn count_divisible(dir: &Path, config: ConfigChoice) -> usize {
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
        .filter(|f| f.metric == "divisible_package")
        .count()
}

#[test]
fn divisible_package_is_off_by_default_and_opts_in_through_a_config() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("src");
    for (p, s) in layout("pkg", &sizes(&[8, 8, 8]), "mod.jl") {
        write(&src.join(p), &s);
    }
    assert_eq!(
        count_divisible(&src, ConfigChoice::Given(Config::default())),
        0
    );
    let toml = dir.path().join("on.toml");
    write(&toml, "[rules]\ndivisible_package = true\n");
    let on = ConfigChoice::Discover(ConfigSources {
        explicit: Some(toml),
        ..ConfigSources::default()
    });
    assert_eq!(count_divisible(&src, on), 1);
}
