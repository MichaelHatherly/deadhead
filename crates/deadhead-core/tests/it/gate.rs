use crate::support;

use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{
    AnalyzeError, AnalyzeRequest, Band, Config, ConfigChoice, Finding, FindingKind, Findings,
    Location, Overrides, SkipReason, SkippedFile, analyze, errors, floor_keys, high_floor, ratchet,
};
use deadhead_testkit::scan::request;
use support::grammars::TestGrammars;
use support::indexed::padding;
use support::scripts;
use tempfile::TempDir;

/// A finding's metric, value and sorted `(file, line, unit)` sites.
type Key = (String, Option<i64>, Vec<(String, usize, String)>);

/// Each finding as its metric, value and sorted sites, the identity two scans agree on.
fn keyset(findings: &Findings) -> Vec<Key> {
    let mut keys: Vec<_> = findings
        .iter()
        .map(|f| {
            let mut sites: Vec<_> = f
                .locations
                .iter()
                .map(|l| (l.file.clone(), l.line, l.unit.clone()))
                .collect();
            sites.sort();
            (f.metric.clone(), f.value, sites)
        })
        .collect();
    keys.sort();
    keys
}

// An over-band function and a merely-warn one, in a corpus small enough that the warn
// value and an unrelated ok value both rank at the top. The floor keeps the high-band
// finding and drops the warn and the percentile-only ones.
#[test]
fn the_floor_keeps_only_high_band_findings() {
    let dir = TempDir::new().unwrap();
    let mut deep = String::from("return x");
    for i in (0..=5).rev() {
        deep = format!("if x > {i}\n{deep}\nend");
    }
    fs::write(
        dir.path().join("a.jl"),
        format!("function fa(x)\n{deep}\nend\n"),
    )
    .unwrap();
    fs::write(
        dir.path().join("b.jl"),
        "function fb(a, b, c, d, e)\n    return a\nend\n",
    )
    .unwrap();
    fs::write(dir.path().join("pad.jl"), padding(20)).unwrap();
    let req = request(&[dir.path()]);
    let grammars = TestGrammars::new();

    // `analyze` surfaces the findings the floor must drop, so the floor filters them out
    // rather than never seeing them.
    let found = analyze(&req, &grammars).unwrap().findings.active();
    assert!(
        found
            .iter()
            .any(|f| f.metric == "parameter_count" && f.absolute == Band::Warn)
    );
    assert!(found.iter().any(|f| f.metric == "cyclomatic"
        && f.absolute == Band::Ok
        && f.percentile.unwrap_or(0.0) >= 0.95));

    let errs = errors(&req, &grammars, None).unwrap().findings;
    assert!(
        errs.iter()
            .any(|f| f.metric == "nesting_depth" && f.absolute == Band::High)
    );
    assert!(!errs.iter().any(|f| f.metric == "parameter_count"));
    assert!(!errs.iter().any(|f| f.metric == "cyclomatic"));
    assert!(errs.iter().all(|f| f.absolute == Band::High));
}

// The floor is the high-band filter over the active findings, over a real corpus.
#[test]
fn the_floor_equals_the_high_band_filter() {
    let corpus =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-grammars/tests/fixtures/corpus");
    let roots = [corpus.join("julia"), corpus.join("python")];
    let req = request(&[&roots[0], &roots[1]]);
    let grammars = TestGrammars::new();
    let errs = errors(&req, &grammars, None).unwrap().findings;
    let all = analyze(&req, &grammars).unwrap().findings.active();
    assert!(
        !errs.is_empty(),
        "the fixture corpus plants high-band findings"
    );
    assert_eq!(keyset(&errs), keyset(&high_floor(&all)));
    let hand: Vec<_> = all
        .iter()
        .filter(|f| f.absolute == Band::High)
        .cloned()
        .collect();
    assert_eq!(keyset(&errs), keyset(&Findings::new(hand, Vec::new())));
}

// A suppressed finding lifts the gate.
#[test]
fn a_suppressed_finding_leaves_the_floor() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("m.jl");
    let src = "function f(x)\n    try\n        g(x)\n    catch\n    end\nend\n";
    fs::write(&file, src).unwrap();
    let grammars = TestGrammars::new();
    let errs = errors(&request(&[dir.path()]), &grammars, None)
        .unwrap()
        .findings;
    assert!(errs.iter().any(|f| f.metric == "empty_catch"));
    fs::write(&file, format!("# deadhead-ignore-file: empty_catch\n{src}")).unwrap();
    let errs = errors(&request(&[dir.path()]), &grammars, None)
        .unwrap()
        .findings;
    assert!(!errs.iter().any(|f| f.metric == "empty_catch"));
}

// The gate reads the same config as `analyze`, overrides included: a band it tightens
// puts a finding on the floor.
#[test]
fn the_floor_follows_the_config() {
    let dir = TempDir::new().unwrap();
    // `f` is exported, so the unreferenced pass stays quiet and the band is all in play.
    fs::write(
        dir.path().join("m.jl"),
        "export f\nfunction f(a, b)\n    a + b\nend\n",
    )
    .unwrap();
    let grammars = TestGrammars::new();
    assert!(
        errors(&request(&[dir.path()]), &grammars, None)
            .unwrap()
            .findings
            .is_empty()
    );
    let tight = Config::from_toml("[bands]\nparameter_count = [1, 2]\n", Path::new("c.toml"))
        .unwrap()
        .config;
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(tight),
        overrides: Overrides {
            cut: Some(2.0),
            ..Overrides::default()
        },
        ..request(&[dir.path()])
    };
    let errs = errors(&req, &grammars, None).unwrap().findings;
    assert!(errs.iter().any(|f| f.metric == "parameter_count"));
}

#[test]
fn the_ratchet_needs_a_repository() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("m.jl"), "f(x) = x\n").unwrap();
    let err = errors(&request(&[dir.path()]), &TestGrammars::new(), Some("HEAD")).unwrap_err();
    assert!(matches!(err, AnalyzeError::NoRepository("since")), "{err}");
}

fn finding(metric: &str, value: i64, locations: &[Location]) -> Finding {
    Finding {
        metric: metric.to_owned(),
        kind: FindingKind::Scalar,
        value: Some(value),
        absolute: Band::High,
        percentile: None,
        suppressed: false,
        locations: locations.to_vec(),
        distance: None,
    }
}

/// A root holding `a.jl`, `b.jl` and `c.jl`, for ratchet tests that compare a head scan
/// with a base.
struct Home(TempDir);

impl Home {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        for name in ["a.jl", "b.jl", "c.jl"] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        Self(dir)
    }

    fn at(&self, file: &str, unit: &str) -> Location {
        let path: PathBuf = self.0.path().join(file);
        Location::new(path.to_string_lossy(), 1, unit)
    }

    /// How many of `head` the ratchet reports as new against `base`.
    fn new_findings(&self, head: Vec<Finding>, base: Vec<Finding>) -> usize {
        let root = self.0.path();
        let base = floor_keys(&Findings::new(base, Vec::new()), root);
        ratchet(&Findings::new(head, Vec::new()), &base, root).len()
    }
}

// Which locations identify a finding depends on its metric. A file-level finding is the
// file: another representative at the same value is the same finding, a higher value is
// worsening.
#[test]
fn the_ratchet_identifies_a_file_level_finding_by_its_file() {
    let home = Home::new();
    let at = |file: &str, unit: &str| home.at(file, unit);
    let new = |head: Vec<Finding>, base: Vec<Finding>| home.new_findings(head, base);
    let hub = finding(
        "hub",
        3,
        &[at("a.jl", ""), at("a.jl", "x"), at("a.jl", "y")],
    );
    assert_eq!(
        new(
            vec![finding("hub", 3, &[at("a.jl", ""), at("a.jl", "z")])],
            vec![hub.clone()]
        ),
        0
    );
    assert_eq!(
        new(
            vec![finding(
                "hub",
                4,
                &[at("a.jl", ""), at("a.jl", "x"), at("a.jl", "y")]
            )],
            vec![hub.clone()]
        ),
        1
    );
    assert_eq!(
        new(vec![finding("hub", 3, &[at("b.jl", "")])], vec![hub]),
        1
    );
}

// A finding about one unit is that unit, whatever it points at.
#[test]
fn the_ratchet_identifies_a_unit_level_finding_by_its_unit() {
    let home = Home::new();
    let at = |file: &str, unit: &str| home.at(file, unit);
    let new = |head: Vec<Finding>, base: Vec<Finding>| home.new_findings(head, base);
    let envy = finding("misplaced", 80, &[at("a.jl", "f"), at("b.jl", "")]);
    assert_eq!(
        new(
            vec![finding("misplaced", 70, &[at("a.jl", "f"), at("c.jl", "")])],
            vec![envy.clone()]
        ),
        0
    );
    assert_eq!(
        new(
            vec![finding("misplaced", 90, &[at("a.jl", "f"), at("b.jl", "")])],
            vec![envy]
        ),
        1
    );
}

// A finding whose sites are the edit keeps its exact site set, so one more site is new.
#[test]
fn the_ratchet_identifies_an_edit_finding_by_its_exact_sites() {
    let home = Home::new();
    let at = |file: &str, unit: &str| home.at(file, unit);
    let new = |head: Vec<Finding>, base: Vec<Finding>| home.new_findings(head, base);
    let edge = finding("back_edge", 90, &[at("a.jl", ""), at("a.jl", "f")]);
    assert_eq!(new(vec![edge.clone()], vec![edge.clone()]), 0);
    assert_eq!(
        new(
            vec![finding(
                "back_edge",
                90,
                &[at("a.jl", ""), at("a.jl", "f"), at("a.jl", "g")]
            )],
            vec![edge]
        ),
        1
    );
}

// A clone's members are interchangeable sites of one claim: a clone that lost a copy is
// the one it shrank from, and one that gained a copy is new.
#[test]
fn the_ratchet_matches_a_shrunk_clone_and_reports_a_grown_one() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::write(root.join("m.jl"), "").unwrap();
    let at = |unit: &str| Location::new(root.join("m.jl").to_string_lossy(), 1, unit);
    let new = |head: Finding, base: Finding| -> usize {
        let base = floor_keys(&Findings::new(vec![base], Vec::new()), root);
        ratchet(&Findings::new(vec![head], Vec::new()), &base, root).len()
    };
    let triple = finding("duplicate", 3, &[at("a"), at("b"), at("c")]);
    let pair = finding("duplicate", 2, &[at("a"), at("b")]);
    assert_eq!(new(pair.clone(), triple.clone()), 0);
    assert_eq!(new(triple, pair), 1);
}

// Each base finding accounts for one working-tree finding, and an exact match is taken
// before a shrunk one, so a shrunk copy never spends the base an unchanged one needs.
#[test]
fn the_ratchet_spends_each_base_finding_once() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::write(root.join("m.jl"), "").unwrap();
    let at = |unit: &str| Location::new(root.join("m.jl").to_string_lossy(), 1, unit);
    let flag = finding("empty_catch", 0, &[at("f")]);
    let base = floor_keys(&Findings::new(vec![flag.clone()], Vec::new()), root);
    let head = Findings::new(vec![flag.clone(), flag], Vec::new());
    assert_eq!(ratchet(&head, &base, root).len(), 1);

    let pair = finding("duplicate", 2, &[at("a"), at("b")]);
    let triple = finding("duplicate", 3, &[at("a"), at("b"), at("c")]);
    let base = floor_keys(
        &Findings::new(vec![triple.clone(), pair.clone()], Vec::new()),
        root,
    );
    let head = Findings::new(vec![pair, triple], Vec::new());
    assert!(ratchet(&head, &base, root).is_empty());
}

// A clone's module-graph distance orders the report and nothing else, so the ratchet keys a
// ranked finding exactly as it keys the same finding unranked.
#[test]
fn the_ratchet_key_ignores_a_clone_distance() {
    let dir = TempDir::new().unwrap();
    let unranked = finding("duplicate", 2, &[Location::new("a.jl", 1, "f")]);
    let ranked = Finding {
        distance: Some(3),
        ..unranked.clone()
    };
    let keys = |f: Finding| floor_keys(&Findings::new(vec![f], Vec::new()), dir.path());
    assert_eq!(keys(ranked.clone()), keys(unranked.clone()));
    assert_eq!(
        high_floor(&Findings::new(vec![ranked], Vec::new())).len(),
        high_floor(&Findings::new(vec![unranked], Vec::new())).len()
    );
}

// A location's line, column, label and enclosing callable are evidence, never identity: a
// library upgrade that renames the matched function, or an edit that moves the site, keys
// the finding as before.
#[test]
fn the_ratchet_key_ignores_a_sites_evidence() {
    let dir = TempDir::new().unwrap();
    let plain = finding("library_duplicate", 90, &[Location::new("a.jl", 3, "f")]);
    let moved = finding(
        "library_duplicate",
        90,
        &[Location {
            label: "lib v2: renamed_helper".to_owned(),
            column: 7,
            within: "outer".to_owned(),
            ..Location::new("a.jl", 13, "f")
        }],
    );
    let keys = |f: Finding| floor_keys(&Findings::new(vec![f], Vec::new()), dir.path());
    assert_eq!(keys(moved), keys(plain));
}

/// Findings holding one `duplicate`, with `unmatched` as the pattern rules that matched
/// nothing.
fn one_duplicate(unmatched: Vec<String>) -> Findings {
    Findings::new(
        vec![finding("duplicate", 2, &[Location::new("a.jl", 1, "f")])],
        unmatched,
    )
}

/// `found` ratcheted against its own floor.
fn self_ratcheted(found: &Findings) -> Findings {
    let dir = TempDir::new().unwrap();
    let keys = floor_keys(found, dir.path());
    ratchet(found, &keys, dir.path())
}

// A gate that reads only the floor still says which script rules did not run, so a passing
// gate is never mistaken for one those rules were checked by.
#[test]
fn the_gates_keep_the_skipped_script_rules() {
    let skipped = vec![scripts::skipped(
        "todo_left",
        "lint/todo.lua",
        "not trusted",
    )];
    let found = one_duplicate(Vec::new()).with_skipped_scripts(skipped.clone());
    assert_eq!(high_floor(&found).skipped_scripts(), skipped);
    let ratcheted = self_ratcheted(&found);
    assert!(ratcheted.is_empty());
    assert_eq!(ratcheted.skipped_scripts(), skipped);
}

// A gate passing over a scan that left files out still lists them.
#[test]
fn the_gates_keep_the_skipped_files() {
    let skipped = vec![SkippedFile {
        path: PathBuf::from("parser.c"),
        reason: SkipReason::GeneratedMarker { line: 1 },
    }];
    let found = one_duplicate(Vec::new()).with_skipped_files(skipped.clone());
    assert_eq!(high_floor(&found).skipped_files(), skipped);
    assert_eq!(self_ratcheted(&found).skipped_files(), skipped);
}

// Likewise a gate names the pattern rules that matched nothing, since a broken rule's
// silence would otherwise read as a gate it passed.
#[test]
fn the_gates_keep_the_unmatched_pattern_rules() {
    let found = one_duplicate(vec!["no_such_shape".to_owned()]);
    assert_eq!(high_floor(&found).unmatched(), ["no_such_shape"]);
    let ratcheted = self_ratcheted(&found);
    assert!(ratcheted.is_empty());
    assert_eq!(ratcheted.unmatched(), ["no_such_shape"]);
}

// Likewise a gate says which scripts ran only under a run-wide opt-in.
#[test]
fn the_gates_keep_the_opted_in_scripts() {
    let opted = vec![scripts::opted_in(
        "todo_left",
        "lint/todo.lua",
        "trusted for this run by --trust-repo",
    )];
    let found = one_duplicate(Vec::new()).with_opted_in_scripts(opted.clone());
    assert_eq!(high_floor(&found).opted_in_scripts(), opted);
    assert_eq!(self_ratcheted(&found).opted_in_scripts(), opted);
}
