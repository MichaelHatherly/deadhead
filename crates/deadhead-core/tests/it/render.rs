//! The text report and GitHub annotations a scan prints, ported from Dendro.jl's
//! `test/report.jl` rendering items, plus snapshots of every layout rule.

use crate::support;

use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{
    AnalyzeRequest, Band, Config, ConfigChoice, Finding, FindingKind, Findings, Location,
    OptedInScript, SkipReason, SkippedFile, SkippedScript, analyze, closing_notes,
    github_annotations, score_suffix, text_report,
};
use deadhead_lua::LuaHost;
use support::grammars::TestGrammars;
use tempfile::TempDir;

fn scan(path: &Path) -> Findings {
    let request = AnalyzeRequest {
        config: ConfigChoice::Given(Config::default()),
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![path.to_owned()])
        }
    };
    analyze(&request, &TestGrammars::new()).unwrap().findings
}

fn finding(metric: &str, value: Option<i64>, absolute: Band, percentile: Option<f64>) -> Finding {
    Finding {
        metric: metric.to_owned(),
        kind: if value.is_some() {
            FindingKind::Scalar
        } else {
            FindingKind::Flag
        },
        value,
        absolute,
        percentile,
        suppressed: false,
        locations: vec![Location::new("src/a.jl", 3, "f")],
        distance: None,
    }
}

/// One finding of each shape the renderers distinguish: a ranked scalar, a flag on an
/// unnamed site, a labelled multi-site finding, and a suppressed one.
fn sample() -> Findings {
    let mut unnamed = finding("empty_catch", None, Band::High, None);
    unnamed.locations[0] = Location::new("src/a.jl", 9, "");
    let mut cluster = finding("duplicate", Some(2), Band::Warn, None);
    cluster.distance = Some(3);
    cluster.locations = vec![
        Location {
            label: "pulled toward src/c.jl".to_owned(),
            ..Location::new("src/b.jl", 4, "g")
        },
        Location::new("src/c.jl", 12, "h"),
        Location {
            label: "copy".to_owned(),
            ..Location::new("src/d.jl", 7, "")
        },
    ];
    let mut muted = finding("nesting_depth", Some(7), Band::High, Some(1.0));
    muted.suppressed = true;
    Findings::new(
        vec![
            finding("cyclomatic", Some(14), Band::Warn, Some(0.97)),
            unnamed,
            cluster,
            muted,
        ],
        vec!["no_eval".to_owned(), "bare_print".to_owned()],
    )
}

#[test]
fn report_formatting() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("c.jl");
    fs::write(&path, "function f(a, b, c, d, e, f)\n    1\nend\n").unwrap();
    let out = text_report(&scan(&path), true);
    assert!(out.contains("parameter_count"), "{out}");
    assert!(out.contains("c.jl:1"), "{out}");
}

#[test]
fn github_annotations_render_a_warn_band_scalar_as_a_warning() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("c.jl");
    fs::write(&path, "function f(a, b, c, d, e, f)\n    1\nend\n").unwrap();
    let out = github_annotations(&scan(&path));
    let lines: Vec<_> = out
        .lines()
        .filter(|l| l.contains("parameter_count"))
        .collect();
    let [line] = lines[..] else {
        panic!("one parameter_count line expected: {out}")
    };
    assert!(line.starts_with("::warning "), "{line}");
    let file = path
        .to_string_lossy()
        .replace('\\', "/")
        .replace(':', "%3A")
        .replace(',', "%2C");
    assert!(line.contains(&format!("file={file}")), "{line}");
    assert!(line.contains("line=1"), "{line}");
    assert!(line.contains("title=deadhead%3A parameter_count"), "{line}");
    assert!(line.contains("parameter_count 6"), "{line}");
}

#[test]
fn github_annotations_render_a_flag_as_an_error() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("e.jl");
    fs::write(&path, "function g()\nend\n").unwrap();
    let out = github_annotations(&scan(&path));
    assert!(out.contains("::error "), "{out}");
    assert!(out.contains("empty_body"), "{out}");
}

#[test]
fn github_annotations_skip_suppressed_findings() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("s.jl");
    fs::write(
        &path,
        "# deadhead-ignore: parameter_count\nfunction f(a, b, c, d, e, f)\nend\n",
    )
    .unwrap();
    let findings = scan(&path);
    let out = github_annotations(&findings);
    assert!(out.contains("empty_body"), "{out}");
    assert!(!out.contains("parameter_count"), "{out}");
    // One line per unsuppressed finding: no message injects a newline.
    let lines = out.lines().filter(|l| !l.is_empty()).count();
    assert_eq!(lines, findings.iter().filter(|f| !f.suppressed).count());
}

#[test]
fn text_report_layout() {
    insta::assert_snapshot!(text_report(&sample(), true));
}

// Each clone spread reads as the boundary its copies sit across.
#[test]
fn text_report_names_a_clone_clusters_spread() {
    let spread = |d: u8| {
        let mut f = finding("duplicate", Some(2), Band::High, None);
        f.distance = Some(d);
        let out = text_report(&Findings::new(vec![f], Vec::new()), true);
        out.lines().next().unwrap().to_owned()
    };
    assert!(spread(0).ends_with("duplicate 2 (high) within one file"));
    assert!(spread(1).ends_with("duplicate 2 (high) within one directory"));
    assert!(spread(2).ends_with("duplicate 2 (high) within one community"));
    assert!(spread(3).ends_with("duplicate 2 (high) across communities"));
}

/// A duplicate across three files with a directive at the first copy alone.
fn partly_accepted() -> Findings {
    let mut f = finding("duplicate", Some(3), Band::High, None);
    f.locations = vec![
        Location {
            accepted: true,
            ..Location::new("src/a.jl", 3, "f")
        },
        Location::new("src/b.jl", 4, "g"),
        Location::new("src/c.jl", 5, "h"),
    ];
    Findings::new(vec![f], Vec::new())
}

// A clone needs a directive at every copy, so a report on one accepted at some names the
// copies still without one: the edit that finishes accepting it.
#[test]
fn text_report_names_the_copies_a_partly_accepted_clone_lacks_a_directive_at() {
    let out = text_report(&partly_accepted(), true);
    assert!(
        out.contains(
            "    accepted at 1 of 3 sites: add `deadhead-ignore: duplicate` at src/b.jl:4 and \
             src/c.jl:5 to accept it\n"
        ),
        "{out}"
    );
}

#[test]
fn github_annotations_name_the_copies_a_partly_accepted_clone_lacks_a_directive_at() {
    let out = github_annotations(&partly_accepted());
    assert!(
        out.contains(
            "; accepted at 1 of 3 sites: add `deadhead-ignore: duplicate` at src/b.jl:4 and \
             src/c.jl:5 to accept it"
        ),
        "{out}"
    );
}

#[test]
fn text_report_of_nothing_says_so() {
    assert_eq!(
        text_report(&Findings::new(Vec::new(), Vec::new()), true),
        "No findings.\n"
    );
}

#[test]
fn text_report_of_only_suppressed_findings_counts_them() {
    let mut muted = finding("cyclomatic", Some(14), Band::Warn, None);
    muted.suppressed = true;
    assert_eq!(
        text_report(&Findings::new(vec![muted], Vec::new()), true),
        "1 finding(s) suppressed by directives\n"
    );
}

// A finding only its percentile fired sits at the `ok` band; the text report leaves it out
// unless asked, as the language server, hooks and MCP server do, and says how many it hid.
#[test]
fn text_report_hides_percentile_only_findings_unless_asked() {
    let findings = Findings::new(
        vec![
            finding("cyclomatic", Some(14), Band::Warn, Some(0.97)),
            finding("function_length", Some(40), Band::Ok, Some(0.99)),
        ],
        Vec::new(),
    );
    assert_eq!(
        text_report(&findings, false),
        "src/a.jl:3  f  cyclomatic 14 (warn; p97)\n\
         1 finding(s) ranked by percentile alone hidden; --all shows them\n"
    );
    assert_eq!(
        text_report(&findings, true),
        "src/a.jl:3  f  cyclomatic 14 (warn; p97)\n\
         src/a.jl:3  f  function_length 40 (ok; p99)\n"
    );
}

#[test]
fn text_report_of_only_percentile_only_findings_counts_them() {
    let ranked = finding("function_length", Some(40), Band::Ok, Some(0.99));
    assert_eq!(
        text_report(&Findings::new(vec![ranked], Vec::new()), false),
        "1 finding(s) ranked by percentile alone hidden; --all shows them\n"
    );
}

fn skipped_todo() -> Findings {
    Findings::new(Vec::new(), Vec::new()).with_skipped_scripts(vec![SkippedScript {
        rule: "todo_left".to_owned(),
        script: PathBuf::from("/repo/lint/todo.lua"),
        reason: "not trusted; run `deadhead trust /repo` once you have read it".to_owned(),
    }])
}

// A skipped script rule ran on nothing, so a clean report says which rules it did not run
// rather than reading as clean for them too.
#[test]
fn text_report_lists_skipped_script_rules() {
    assert_eq!(
        text_report(&skipped_todo(), true),
        "No findings.\n\
         warning: script rule(s) skipped, so they reported nothing:\n\
         \x20 `todo_left` (/repo/lint/todo.lua): not trusted; \
         run `deadhead trust /repo` once you have read it\n"
    );
}

#[test]
fn github_annotations_warn_of_skipped_script_rules() {
    assert_eq!(
        github_annotations(&skipped_todo()),
        "::warning title=deadhead%3A skipped script::rule `todo_left` \
         (script /repo/lint/todo.lua) did not run: not trusted; \
         run `deadhead trust /repo` once you have read it\n"
    );
}

// A pattern rule that matched nothing may be broken, and CI reads only the annotations.
#[test]
fn github_annotations_warn_of_unmatched_pattern_rules() {
    let found = Findings::new(
        Vec::new(),
        vec!["no_loops".to_owned(), "no_eval".to_owned()],
    );
    assert_eq!(
        github_annotations(&found),
        "::warning title=deadhead%3A unmatched pattern rule::\
         pattern rule(s) matched nothing: no_eval, no_loops\n"
    );
}

fn opted_in_todo() -> Findings {
    Findings::new(Vec::new(), Vec::new()).with_opted_in_scripts(vec![OptedInScript {
        rule: "todo_left".to_owned(),
        script: PathBuf::from("/repo/lint/todo.lua"),
        reason: "trusted for this run by --trust-repo".to_owned(),
    }])
}

// A script that ran without recorded trust ran unreviewed code, so the report says so.
#[test]
fn text_report_lists_opted_in_script_rules() {
    assert_eq!(
        text_report(&opted_in_todo(), true),
        "No findings.\n\
         note: script rule(s) ran without recorded trust, under a run-wide opt-in:\n\
         \x20 `todo_left` (/repo/lint/todo.lua): trusted for this run by --trust-repo\n"
    );
}

#[test]
fn github_annotations_note_opted_in_script_rules() {
    assert_eq!(
        github_annotations(&opted_in_todo()),
        "::notice title=deadhead%3A untrusted script::rule `todo_left` \
         (script /repo/lint/todo.lua) ran without recorded trust: \
         trusted for this run by --trust-repo\n"
    );
}

#[test]
fn github_annotations_layout() {
    insta::assert_snapshot!(github_annotations(&sample()));
}

#[test]
fn github_annotations_escape_messages_and_properties() {
    let mut f = finding("odd,metric", Some(3), Band::Warn, None);
    f.locations = vec![
        Location::new("C:/a,b%.jl", 2, "f"),
        Location {
            label: "50%\nof it\r".to_owned(),
            ..Location::new("x.jl", 5, "")
        },
    ];
    insta::assert_snapshot!(github_annotations(&Findings::new(vec![f], Vec::new())));
}

#[test]
fn score_suffix_rounds_the_percentile_half_to_even() {
    let at = |p| score_suffix(&finding("cyclomatic", Some(2), Band::Ok, p));
    assert_eq!(at(None), "(ok)");
    assert_eq!(at(Some(0.125)), "(ok; p12)");
    assert_eq!(at(Some(0.375)), "(ok; p38)");
    assert_eq!(at(Some(0.966)), "(ok; p97)");
    assert_eq!(at(Some(1.0)), "(ok; p100)");
    let high = finding("empty_body", None, Band::High, None);
    assert_eq!(score_suffix(&high), "(high)");
}

// The notes closing the text report stand alone for a frontend that lists findings its own
// way.
#[test]
fn closing_notes_close_the_text_report() {
    let findings = sample().with_skipped_scripts(vec![SkippedScript {
        rule: "todo".to_owned(),
        script: PathBuf::from("lint/todo.lua"),
        reason: "not trusted".to_owned(),
    }]);
    let notes = closing_notes(&findings);
    assert!(notes.starts_with("warning: pattern rule(s) matched nothing: bare_print, no_eval\n"));
    assert!(
        notes.contains("`todo` (lint/todo.lua): not trusted"),
        "{notes}"
    );
    assert!(text_report(&findings, true).ends_with(&notes));
}

fn skipped_parser() -> Findings {
    Findings::new(Vec::new(), Vec::new()).with_skipped_files(vec![
        SkippedFile {
            path: PathBuf::from("src/parser.c"),
            reason: SkipReason::GeneratedMarker { line: 1 },
        },
        SkippedFile {
            path: PathBuf::from("data/table.c"),
            reason: SkipReason::TooLarge {
                bytes: 9_000_000,
                limit: 5_000_000,
            },
        },
    ])
}

// A file left out before parsing reports nothing, so the report names it and why, and
// says which setting reads it again, rather than reading as clean.
#[test]
fn text_report_lists_the_files_left_out_before_parsing() {
    assert_eq!(
        text_report(&skipped_parser(), false),
        "No findings.\n\
         note: 2 file(s) skipped as generated, vendored or too large; \
         `scan_generated`, `scan_vendored` and `max_file_bytes` in .deadhead.toml read them:\n\
         \x20 data/table.c: 9000000 bytes, over the 5000000-byte `max_file_bytes` limit\n\
         \x20 src/parser.c: generated, marked on line 1\n"
    );
}

#[test]
fn github_annotations_notice_each_file_left_out() {
    let out = github_annotations(&skipped_parser());
    assert!(
        out.contains(
            "::notice file=src/parser.c,title=deadhead%3A skipped file::\
             generated, marked on line 1\n"
        ),
        "{out}"
    );
    assert!(out.contains("::notice file=data/table.c,"), "{out}");
}
