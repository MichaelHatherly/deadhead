//! Testing a pattern rule against its fixtures. Ports Dendro.jl's `test/pattern_tests.jl`.

use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{Config, FailureKind, PatternTestFailure, PredicateRegistry, check_patterns};
use deadhead_grammars::Registry;
use tempfile::TempDir;

const LOOP_RULE: &str = "[patterns.loop_rule]\nmessage = \"m\"\n";

/// A pattern directory holding `query` as Julia's rule query, and `fixture` as its Julia
/// fixture when given.
fn pattern_dir(query: &str, fixture: Option<&str>) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("patterns");
    fs::create_dir_all(dir.join("tests")).unwrap();
    fs::write(dir.join("julia.patterns.scm"), query).unwrap();
    if let Some(fixture) = fixture {
        fs::write(dir.join("tests").join("julia.jl"), fixture).unwrap();
    }
    (tmp, dir)
}

fn check(toml: &str, dirs: &[PathBuf]) -> Vec<PatternTestFailure> {
    let config = Config::from_toml(toml, Path::new(".deadhead.toml"))
        .unwrap()
        .config;
    check_patterns(
        &config,
        dirs,
        &Registry::new(),
        &PredicateRegistry::builtin(),
    )
    .unwrap()
    .failures
}

/// Asserts `loop_rule`, matched by `query`, passes its Julia `fixture`, or passes with none.
#[track_caller]
fn assert_loop_rule_passes(query: &str, fixture: Option<&str>) {
    let (_tmp, dir) = pattern_dir(query, fixture);
    assert_eq!(check(LOOP_RULE, &[dir]), Vec::new(), "{fixture:?}");
}

#[test]
fn a_fixture_pins_what_a_rule_must_and_must_not_match() {
    // Every `while` is marked and nothing else is, so the rule and the fixture agree.
    let fixture = "function ok(x)\n    while x    # deadhead-expect: loop_rule\n        g()\n    \
                   end\n    for i in x\n    end\nend\n";
    assert_loop_rule_passes("(while_statement) @loop_rule\n", Some(fixture));
}

#[test]
fn a_fixture_catches_a_false_positive() {
    // Too broad: catches every loop, where the fixture says only `while` was wanted.
    let fixture = "function ok(x)\n    while x    # deadhead-expect: loop_rule\n    end\n    for i in x\n    end\nend\n";
    let (_tmp, dir) = pattern_dir(
        "[(while_statement) (for_statement)] @loop_rule\n",
        Some(fixture),
    );
    let fails = check(LOOP_RULE, std::slice::from_ref(&dir));
    // The unmarked `for` fired. Only checking that a rule matched something would have
    // passed this, which is why the unexpected direction is the point.
    assert_eq!(
        fails,
        vec![PatternTestFailure {
            file: dir.join("tests").join("julia.jl"),
            line: 4,
            rule: "loop_rule".to_owned(),
            kind: FailureKind::Unexpected,
        }]
    );
}

#[test]
fn a_fixture_catches_a_missed_expectation() {
    // Too narrow: the fixture expects both loops, the rule finds only `while`.
    let fixture = "function ok(x)\n    while x    # deadhead-expect: loop_rule\n    end\n    \
                   for i in x # deadhead-expect: loop_rule\n    end\nend\n";
    let (_tmp, dir) = pattern_dir("(while_statement) @loop_rule\n", Some(fixture));
    let fails = check(LOOP_RULE, &[dir]);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert_eq!(fails[0].kind, FailureKind::Missed);
    assert_eq!(fails[0].line, 4);
}

#[test]
fn a_fixture_comment_about_the_marker_is_not_a_marker() {
    // A fixture explaining itself names its own rules, and a marker is read from the start
    // of a comment for the reason a `deadhead-ignore` is: prose about the mechanism would
    // otherwise expect a match on the line under it.
    let fixture = "# This file marks a line with `deadhead-expect: loop_rule` where the rule must \
                   fire.\nfunction ok(x)\n    while x    # deadhead-expect: loop_rule\n    end\nend\n";
    assert_loop_rule_passes("(while_statement) @loop_rule\n", Some(fixture));
}

#[test]
fn a_rule_with_no_fixture_is_not_a_failure() {
    // Requiring one would be friction on a two-line house rule, and the zero-match report
    // already covers the rule that never fires.
    assert_loop_rule_passes("(while_statement) @loop_rule\n", None);
}

#[test]
fn no_declared_rule_checks_nothing() {
    let fixture = "f(x) = x # deadhead-expect: loop_rule\n";
    let (_tmp, dir) = pattern_dir("", Some(fixture));
    assert_eq!(check("", &[dir]), Vec::new());
}

#[test]
fn a_failure_reads_as_its_site_rule_and_direction() {
    let missed = PatternTestFailure {
        file: PathBuf::from("tests/julia.jl"),
        line: 4,
        rule: "loop_rule".to_owned(),
        kind: FailureKind::Missed,
    };
    assert_eq!(
        missed.to_string(),
        format!(
            "{}:4  loop_rule  expected but not matched",
            Path::new("tests/julia.jl").display()
        )
    );
    let unexpected = PatternTestFailure {
        kind: FailureKind::Unexpected,
        ..missed
    };
    assert!(unexpected.to_string().ends_with("matched but not expected"));
}

#[test]
fn a_fixture_is_read_in_every_language_its_extension_names() {
    // One fixture per language, named for the language and carrying one of its extensions.
    // A file whose stem names no language, or another language than its extension's, is
    // not a fixture.
    let (_tmp, dir) = pattern_dir("(while_statement) @loop_rule\n", None);
    fs::write(
        dir.join("python.patterns.scm"),
        "(while_statement) @loop_rule\n",
    )
    .unwrap();
    let tests = dir.join("tests");
    fs::write(tests.join("python.py"), "while x:\n    pass\n").unwrap();
    fs::write(tests.join("notes.jl"), "while x\nend\n").unwrap();
    fs::write(tests.join("python.jl"), "while x\nend\n").unwrap();
    let fails = check(LOOP_RULE, std::slice::from_ref(&dir));
    assert_eq!(
        fails,
        vec![PatternTestFailure {
            file: tests.join("python.py"),
            line: 1,
            rule: "loop_rule".to_owned(),
            kind: FailureKind::Unexpected,
        }]
    );
}
