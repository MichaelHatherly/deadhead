//! `:split_audience` over inline sources. Ports Dendro.jl's `test/split_audience.jl`.

use crate::support::digests;

use std::fmt::Write as _;

use deadhead_core::{
    Band, Finding, FindingKind, MIN_AUDIENCE_FILES, Reading, audience_components,
    cluster_split_audience, corpus_symbols, resolve_linkage,
};
use deadhead_lua::LuaHost;
use digests::digest;

fn split_audience(spec: &[(&str, &str, &str)], band: (usize, usize), cut: f64) -> Vec<Finding> {
    let files = digest(spec);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    let reading = Reading {
        band,
        cut,
        min_files: MIN_AUDIENCE_FILES,
    };
    cluster_split_audience(&files, &table, &linkage, &reading).findings
}

/// The audience groups of the file at `path`, as definition names.
fn groups(spec: &[(&str, &str, &str)], path: &str) -> Vec<Vec<String>> {
    let files = digest(spec);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    let fi = files
        .iter()
        .position(|f| f.path().to_str() == Some(path))
        .unwrap();
    audience_components(&linkage.consumers[fi], &table, 1)
        .into_iter()
        .map(|g| {
            g.into_iter()
                .map(|di| table.defs[di].name.clone())
                .collect()
        })
        .collect()
}

/// A Julia corpus of `(path, source)` pairs, each spliced from a leading `mod.jl`.
fn spliced(files: &[(String, String)]) -> Vec<(String, String)> {
    let mut includes = String::new();
    for (p, _) in files {
        let _ = writeln!(includes, "include(\"{p}\")");
    }
    let mut out = vec![("mod.jl".to_owned(), includes)];
    out.extend(files.iter().cloned());
    out
}

fn julia(spec: &[(String, String)]) -> Vec<(&str, &str, &str)> {
    spec.iter()
        .map(|(p, s)| ("julia", p.as_str(), s.as_str()))
        .collect()
}

fn sites(f: &Finding) -> Vec<(&str, &str, usize)> {
    f.locations
        .iter()
        .map(|l| (l.file.as_str(), l.unit.as_str(), l.line))
        .collect()
}

const MOD3: &str = "include(\"f.jl\")\ninclude(\"x.jl\")\ninclude(\"y.jl\")\n";
const F4: &str = "fa() = 1\nfb() = 2\nfc() = 3\nfd() = 4\n";
const X_AB: &str = "x1() = fa() + fb()\n";
const Y_CD: &str = "y1() = fc() + fd()\n";

/// A Julia corpus splicing the provider `f.jl` beside its consumers `x.jl` and `y.jl`.
fn audiences(f: &str, x: &str, y: &str) -> [(&'static str, &'static str, String); 4] {
    [
        ("julia", "mod.jl", MOD3.to_owned()),
        ("julia", "f.jl", f.to_owned()),
        ("julia", "x.jl", x.to_owned()),
        ("julia", "y.jl", y.to_owned()),
    ]
}

fn two_audiences(f: &str) -> [(&'static str, &'static str, String); 4] {
    audiences(f, X_AB, Y_CD)
}

/// The provider `{provider}{i}.jl`, defining `{defs}a{i}`, `{defs}b{i}` and `{defs}c{i}`,
/// and its consumers `{x}{i}.jl` and `{y}{i}.jl`, which meet on `{defs}b{i}`: one audience.
fn one_audience(i: usize, [provider, defs, x, y]: [&str; 4]) -> [(String, String); 3] {
    [
        (
            format!("{provider}{i}.jl"),
            format!("{defs}a{i}() = 1\n{defs}b{i}() = 2\n{defs}c{i}() = 3\n"),
        ),
        (
            format!("{x}{i}.jl"),
            format!("{x}{i}() = {defs}a{i}() + {defs}b{i}()\n"),
        ),
        (
            format!("{y}{i}.jl"),
            format!("{y}{i}() = {defs}b{i}() + {defs}c{i}()\n"),
        ),
    ]
}

/// Asserts the pass finds no split in `spec` under `band`.
#[track_caller]
fn assert_no_split(spec: &[(&str, &str, &str)], band: (usize, usize)) {
    assert_eq!(
        split_audience(spec, band, 0.95),
        [] as [Finding; 0],
        "{spec:?}"
    );
}

fn borrow<'a>(spec: &'a [(&'a str, &'a str, String)]) -> Vec<(&'a str, &'a str, &'a str)> {
    spec.iter().map(|(l, p, s)| (*l, *p, s.as_str())).collect()
}

// `fa`/`fb` are read only by x.jl and `fc`/`fd` only by y.jl: two consumer sets that never
// meet, so the file splits cleanly in two.
#[test]
fn split_audience_flags_a_file_serving_two_disjoint_audiences() {
    let found = split_audience(&borrow(&two_audiences(F4)), (2, 3), 0.95);
    assert_eq!(found.len(), 1);
    let hit = &found[0];
    assert_eq!(hit.metric, "split_audience");
    assert_eq!(hit.kind, FindingKind::Scalar);
    assert_eq!(hit.value, Some(2));
    assert_eq!(hit.absolute, Band::Warn);
    // Four files, so the percentile gate stays off: only the absolute band fires.
    assert_eq!(hit.percentile, None);
    // One representative definition per audience group, earliest line first.
    assert_eq!(sites(hit), [("f.jl", "fa", 1), ("f.jl", "fc", 3)]);
}

// `fe` is read by both consumers, so the two audiences become one.
#[test]
fn split_audience_merges_groups_a_shared_definition_joins() {
    let spec = [
        ("julia", "mod.jl", MOD3),
        (
            "julia",
            "f.jl",
            "fa() = 1\nfb() = 2\nfc() = 3\nfd() = 4\nfe() = 5\n",
        ),
        ("julia", "x.jl", "x1() = fa() + fb() + fe()\n"),
        ("julia", "y.jl", "y1() = fc() + fd() + fe()\n"),
    ];
    assert_eq!(groups(&spec, "f.jl").len(), 1);
    // One audience is nothing to split, so the pass stays silent whatever the band says.
    assert_no_split(&spec, (1, 2));
}

// Every provider serves one audience, so every scored file sits at the top of the corpus
// distribution; the percentile must not turn that into findings that name no split.
#[test]
fn split_audience_stays_silent_on_a_corpus_of_single_audience_files() {
    let files: Vec<_> = (1..=6)
        .flat_map(|i| one_audience(i, ["p", "p", "x", "y"]))
        .collect();
    let spec = spliced(&files);
    // A cut of 0 puts every scored file at or above the percentile, the worst case.
    assert_eq!(
        split_audience(&julia(&spec), (3, 5), 0.0),
        [] as [deadhead_core::Finding; 0]
    );
}

// A file whose consumed definitions each have a consumer of their own scores zero
// audiences but still counts toward the population: four files score above zero and two
// score zero, which reaches the floor of five only if the zeros are counted.
#[test]
fn split_audience_counts_a_file_that_names_no_audience_into_the_population() {
    let mut files: Vec<(String, String)> = vec![
        (
            "split.jl".into(),
            "sa() = 1\nsb() = 2\nsc() = 3\nsd() = 4\n".into(),
        ),
        ("sx.jl".into(), "sx1() = sa() + sb()\n".into()),
        ("sy.jl".into(), "sy1() = sc() + sd()\n".into()),
    ];
    // One audience apiece: two consumers meeting on `ob`.
    files.extend((1..=3).flat_map(|i| one_audience(i, ["one", "o", "ox", "oy"])));
    // Two consumers but no group of two definitions between them.
    for i in 1..=2 {
        files.push((
            format!("zero{i}.jl"),
            format!("za{i}() = 1\nzb{i}() = 2\nzc{i}() = 3\n"),
        ));
        files.push((format!("zx{i}.jl"), format!("zx{i}() = za{i}()\n")));
        files.push((format!("zy{i}.jl"), format!("zy{i}() = zb{i}()\n")));
    }
    let spec = spliced(&files);
    let spec = julia(&spec);

    assert_eq!(
        groups(&spec, "zero1.jl"),
        [] as [std::vec::Vec<std::string::String>; 0]
    );

    // An unreachable band isolates the percentile half, read only once the population
    // reaches the file floor.
    let found = split_audience(&spec, (99, 100), 0.95);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].locations[0].file, "split.jl");
    assert_eq!(found[0].value, Some(2));
    assert_eq!(found[0].percentile, Some(1.0));
}

// Python declares no exports, so the audience is resolved from references alone.
#[test]
fn split_audience_reads_a_language_with_no_export_marker_the_same_way() {
    let found = split_audience(
        &[
            (
                "python",
                "f.py",
                "def fa():\n    return 1\ndef fb():\n    return 2\ndef fc():\n    return 3\ndef fd():\n    return 4\n",
            ),
            (
                "python",
                "x.py",
                "from f import fa, fb\ndef x1():\n    return fa() + fb()\n",
            ),
            (
                "python",
                "y.py",
                "from f import fc, fd\ndef y1():\n    return fc() + fd()\n",
            ),
        ],
        (2, 3),
        0.95,
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].value, Some(2));
    assert_eq!(sites(&found[0]), [("f.py", "fa", 1), ("f.py", "fc", 5)]);
}

// One consumer file reads everything f.jl offers: one audience, nothing to split.
#[test]
fn split_audience_leaves_a_file_with_one_audience_alone() {
    let spec = [
        ("julia", "mod.jl", "include(\"f.jl\")\ninclude(\"x.jl\")\n"),
        ("julia", "f.jl", F4),
        ("julia", "x.jl", "x1() = fa() + fb()\nx2() = fc() + fd()\n"),
    ];
    assert_no_split(&spec, (1, 2));
}

// Two definitions serving two audiences is too small a file to read as split.
#[test]
fn split_audience_skips_a_file_below_the_unit_floor() {
    assert_no_split(
        &borrow(&audiences(
            "fa() = 1\nfb() = 2\n",
            "x1() = fa()\n",
            "y1() = fb()\n",
        )),
        (1, 2),
    );
}

// Each consumer reads one definition: two singleton groups, a helper with a single caller.
#[test]
fn split_audience_needs_two_definitions_per_group() {
    assert_no_split(
        &borrow(&audiences(
            "fa() = 1\nfb() = 2\nfc() = 3\n",
            "x1() = fa()\n",
            "y1() = fb()\n",
        )),
        (1, 2),
    );
}

#[test]
fn split_audience_respects_deadhead_ignore_file() {
    let f = format!("# deadhead-ignore-file: split_audience\n{F4}");
    let found = split_audience(&borrow(&two_audiences(&f)), (2, 3), 0.95);
    assert_eq!(found.len(), 1);
    assert!(found[0].suppressed);
}

#[test]
fn split_audience_reaches_analyze_through_the_config_band() {
    let dir = tempfile::TempDir::new().unwrap();
    for (_, path, src) in two_audiences(F4) {
        std::fs::write(dir.path().join(path), src).unwrap();
    }
    let toml = dir.path().join("c.toml");
    std::fs::write(&toml, "[bands]\nsplit_audience = [2, 3]\n").unwrap();
    let req = deadhead_core::AnalyzeRequest {
        config: deadhead_core::ConfigChoice::Discover(deadhead_core::ConfigSources {
            global: None,
            toplevel: None,
            explicit: Some(toml),
        }),
        ..deadhead_core::AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..deadhead_core::AnalyzeRequest::new(vec![dir.path().to_owned()])
        }
    };
    let found = deadhead_core::analyze(&req, &deadhead_grammars::Registry::new())
        .unwrap()
        .findings;
    let hits: Vec<_> = found
        .iter()
        .filter(|f| f.metric == "split_audience")
        .collect();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].value, Some(2));
    assert!(hits[0].locations[0].file.ends_with("f.jl"));
}

// Naming who each audience serves is what makes the split an edit.
#[test]
fn split_audience_labels_each_group_with_the_files_consuming_it() {
    let found = split_audience(&borrow(&two_audiences(F4)), (2, 3), 0.95);
    let labels: Vec<(&str, &str)> = found[0]
        .locations
        .iter()
        .map(|l| (l.unit.as_str(), l.label.as_str()))
        .collect();
    assert_eq!(labels, [("fa", "used by x.jl"), ("fc", "used by y.jl")]);
}

// A group serving more consumers than a label can name lists the first few and counts the
// rest.
#[test]
fn split_audience_caps_the_consumers_a_label_names() {
    let mut files: Vec<(String, String)> = vec![("f.jl".into(), F4.into())];
    for i in 1..=5 {
        files.push((format!("x{i}.jl"), format!("x{i}() = fa() + fb()\n")));
    }
    files.push(("y.jl".into(), Y_CD.into()));
    let spec = spliced(&files);
    let found = split_audience(&julia(&spec), (2, 3), 0.95);
    assert_eq!(
        found[0].locations[0].label,
        "used by x1.jl, x2.jl, x3.jl, +2 more"
    );
}
