use crate::support::scripts;

use std::path::PathBuf;

use deadhead_core::{
    Band, Finding, FindingKind, Findings, Location, OptedInScript, SkipReason, SkippedFile,
    SkippedScript,
};
use serde_json::json;

fn scalar(file: &str, line: usize, metric: &str, value: i64) -> Finding {
    Finding {
        metric: metric.to_owned(),
        kind: FindingKind::Scalar,
        locations: vec![Location::new(file, line, "f")],
        value: Some(value),
        absolute: Band::Warn,
        percentile: Some(0.97),
        suppressed: false,
        distance: None,
    }
}

fn opted_in(rule: &str) -> OptedInScript {
    scripts::opted_in(
        rule,
        &format!("/repo/lint/{rule}.lua"),
        "trusted for this run by --trust-repo",
    )
}

fn skipped(rule: &str) -> SkippedScript {
    scripts::skipped(rule, &format!("/repo/lint/{rule}.lua"), "not trusted")
}

fn generated(path: &str) -> SkippedFile {
    SkippedFile {
        path: PathBuf::from(path),
        reason: SkipReason::GeneratedMarker { line: 1 },
    }
}

fn flag(file: &str, line: usize, metric: &str) -> Finding {
    Finding {
        metric: metric.to_owned(),
        kind: FindingKind::Flag,
        locations: vec![Location::new(file, line, "")],
        value: None,
        absolute: Band::High,
        percentile: None,
        suppressed: true,
        distance: None,
    }
}

/// Findings holding one of each part of the schema.
fn documented_findings() -> Findings {
    let mut dup = scalar("b.jl", 3, "duplicate", 2);
    dup.locations.push(Location {
        label: "copy".to_owned(),
        ..Location::new("a.jl", 9, "g")
    });
    Findings::new(
        vec![dup, flag("a.jl", 1, "empty_catch")],
        vec!["no_eval".into()],
    )
    .with_skipped_scripts(vec![skipped("todo_left")])
    .with_opted_in_scripts(vec![opted_in("decisions")])
    .with_skipped_files(vec![
        SkippedFile {
            path: PathBuf::from("big.c"),
            reason: SkipReason::TooLarge {
                bytes: 9_000_000,
                limit: 5_000_000,
            },
        },
        SkippedFile {
            path: PathBuf::from("a.c"),
            reason: SkipReason::LinguistGenerated {
                attributes: PathBuf::from(".gitattributes"),
            },
        },
        generated("parser.c"),
    ])
    .with_unjudged_parameters(vec![Location::new("x.c", 4, "f")])
}

/// [`documented_findings`] as the documented schema spells it.
fn documented_json() -> serde_json::Value {
    json!({
        "schema": 3,
        "findings": [
            {
                "metric": "empty_catch", "kind": "flag", "value": null, "absolute": "high",
                "percentile": null, "suppressed": true,
                "locations": [{"file": "a.jl", "line": 1, "unit": "", "label": ""}],
                "distance": null
            },
            {
                "metric": "duplicate", "kind": "scalar", "value": 2, "absolute": "warn",
                "percentile": 0.97, "suppressed": false,
                "locations": [
                    {"file": "b.jl", "line": 3, "unit": "f", "label": ""},
                    {"file": "a.jl", "line": 9, "unit": "g", "label": "copy"}
                ],
                "distance": null
            }
        ],
        "unmatched": ["no_eval"],
        "skipped_scripts": [
            {"rule": "todo_left", "script": "/repo/lint/todo_left.lua", "reason": "not trusted"}
        ],
        "opted_in_scripts": [
            {
                "rule": "decisions", "script": "/repo/lint/decisions.lua",
                "reason": "trusted for this run by --trust-repo"
            }
        ],
        "skipped_files": [
            {"path": "a.c", "reason": "linguist_generated", "attributes": ".gitattributes"},
            {"path": "big.c", "reason": "too_large", "bytes": 9_000_000, "limit": 5_000_000},
            {"path": "parser.c", "reason": "generated_marker", "line": 1}
        ],
        "unjudged_parameters": [{"file": "x.c", "line": 4, "unit": "f", "label": ""}]
    })
}

#[test]
fn findings_serialise_to_the_documented_schema() {
    assert_eq!(
        serde_json::to_value(documented_findings()).unwrap(),
        documented_json()
    );
}

#[test]
fn findings_round_trip_through_json() {
    let fs = Findings::new(
        vec![
            scalar("a.jl", 4, "cyclomatic", 12),
            flag("a.jl", 2, "empty_body"),
        ],
        Vec::new(),
    )
    .with_skipped_scripts(vec![skipped("b"), skipped("a")])
    .with_opted_in_scripts(vec![opted_in("d"), opted_in("c")])
    .with_skipped_files(vec![generated("b.jl"), generated("a.jl")])
    .with_unjudged_parameters(vec![
        Location::new("b.c", 2, "g"),
        Location::new("a.c", 9, "f"),
    ]);
    let text = serde_json::to_string(&fs).unwrap();
    let back: Findings = serde_json::from_str(&text).unwrap();
    assert_eq!(back, fs);
}

#[test]
fn findings_reject_an_unknown_schema_version() {
    let text = r#"{"schema": 1, "findings": [], "unmatched": []}"#;
    let err = serde_json::from_str::<Findings>(text).unwrap_err();
    assert!(err.to_string().contains("schema 1"), "{err}");
}

#[test]
fn findings_sort_by_anchor_then_metric_and_keep_location_order() {
    let mut multi = scalar("a.jl", 5, "duplicate", 2);
    multi.locations.push(Location::new("a.jl", 1, "h"));
    let fs = Findings::new(
        vec![
            scalar("b.jl", 1, "cyclomatic", 11),
            multi,
            scalar("a.jl", 5, "cyclomatic", 11),
            flag("a.jl", 20, "empty_catch"),
        ],
        Vec::new(),
    );
    let order: Vec<_> = fs
        .iter()
        .map(|f| {
            (
                f.locations[0].file.as_str(),
                f.locations[0].line,
                f.metric.as_str(),
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            ("a.jl", 5, "cyclomatic"),
            ("a.jl", 5, "duplicate"),
            ("a.jl", 20, "empty_catch"),
            ("b.jl", 1, "cyclomatic"),
        ]
    );
    // The anchor stays first: a finding's home is read off its first location.
    assert_eq!(fs[1].locations[1].line, 1);
}

#[test]
fn findings_order_is_independent_of_input_order() {
    let items = vec![
        scalar("a.jl", 5, "cyclomatic", 11),
        scalar("a.jl", 5, "cyclomatic", 12),
        flag("a.jl", 5, "cyclomatic"),
    ];
    let mut reversed = items.clone();
    reversed.reverse();
    assert_eq!(
        Findings::new(items, Vec::new()),
        Findings::new(reversed, Vec::new())
    );
}

#[test]
fn active_drops_suppressed_findings() {
    let fs = Findings::new(
        vec![
            scalar("a.jl", 1, "cyclomatic", 11),
            flag("a.jl", 2, "empty_catch"),
        ],
        Vec::new(),
    );
    let active = fs.active();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].metric, "cyclomatic");
}

fn clone(file: &str, line: usize, metric: &str, distance: u8) -> Finding {
    Finding {
        distance: Some(distance),
        ..flag(file, line, metric)
    }
}

// The clone clusters follow every other finding, widest module-graph spread first, so the
// ranking reaches the reader; inside one spread the usual site order decides.
#[test]
fn clone_findings_follow_the_rest_widest_spread_first() {
    let fs = Findings::new(
        vec![
            clone("a.jl", 2, "duplicate", 0),
            clone("b.jl", 5, "duplicate", 3),
            flag("z.jl", 99, "empty_body"),
            clone("a.jl", 3, "near_duplicate", 3),
            scalar("a.jl", 1, "cyclomatic", 12),
            clone("a.jl", 1, "duplicate", 1),
        ],
        Vec::new(),
    );
    let order: Vec<_> = fs
        .iter()
        .map(|f| {
            (
                f.locations[0].file.as_str(),
                f.locations[0].line,
                f.distance,
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            ("a.jl", 1, None),
            ("z.jl", 99, None),
            ("a.jl", 3, Some(3)),
            ("b.jl", 5, Some(3)),
            ("a.jl", 1, Some(1)),
            ("a.jl", 2, Some(0)),
        ]
    );
}

// A producer that knows no distance, Dendro.jl's export among them, may leave it out.
#[test]
fn a_finding_without_a_distance_reads_as_unranked() {
    let text = r#"{"schema": 3, "unmatched": [], "findings": [{"metric": "duplicate",
        "kind": "flag", "value": 2, "absolute": "high", "percentile": null,
        "suppressed": false, "locations": [{"file": "a.jl", "line": 1, "unit": "f"}]}]}"#;
    let fs: Findings = serde_json::from_str(text).unwrap();
    assert_eq!(fs[0].distance, None);
}

#[test]
fn a_clone_distance_survives_the_json_round_trip() {
    let fs = Findings::new(vec![clone("a.jl", 2, "duplicate", 2)], Vec::new());
    let back: Findings = serde_json::from_str(&serde_json::to_string(&fs).unwrap()).unwrap();
    assert_eq!(back[0].distance, Some(2));
}

/// Findings holding one `empty_catch` flag.
fn one_flag() -> Findings {
    Findings::new(vec![flag("a.jl", 1, "empty_catch")], Vec::new())
}

/// The rule each of `scripts` names, read by `rule`.
fn rules<T>(scripts: &[T], rule: fn(&T) -> &str) -> Vec<&str> {
    scripts.iter().map(rule).collect()
}

// A skipped script rule ran on nothing, so every view of the findings keeps naming it: the
// active set a gate reads included, and sorted by rule so the report is deterministic.
#[test]
fn skipped_scripts_stay_with_every_view_of_the_findings() {
    let fs = one_flag().with_skipped_scripts(vec![skipped("zeta"), skipped("alpha")]);
    assert_eq!(rules(fs.skipped_scripts(), |s| &s.rule), ["alpha", "zeta"]);
    assert_eq!(fs.active().skipped_scripts(), fs.skipped_scripts());
    assert!(fs.active().is_empty());
}

// So does a script that ran only under a run-wide opt-in.
#[test]
fn opted_in_scripts_stay_with_every_view_of_the_findings() {
    let fs = one_flag().with_opted_in_scripts(vec![opted_in("zeta"), opted_in("alpha")]);
    assert_eq!(rules(fs.opted_in_scripts(), |s| &s.rule), ["alpha", "zeta"]);
    assert_eq!(fs.active().opted_in_scripts(), fs.opted_in_scripts());
}

// A document from a producer that runs no scripts may leave the list out.
#[test]
fn findings_without_skipped_scripts_read_as_none() {
    let text = r#"{"schema": 3, "findings": [], "unmatched": []}"#;
    let fs: Findings = serde_json::from_str(text).unwrap();
    assert_eq!(fs.skipped_scripts(), []);
    assert_eq!(fs.opted_in_scripts(), []);
}

// An agent reads the error floor first: high, then warn, then what its rank alone fired,
// then what a directive accepted, each band in the canonical order.
#[test]
fn most_severe_first_orders_by_band_and_keeps_the_canonical_order_within_one() {
    let banded = |file: &str, absolute: Band| Finding {
        absolute,
        ..scalar(file, 1, "cyclomatic", 9)
    };
    let mut accepted = banded("a.jl", Band::High);
    accepted.suppressed = true;
    let fs = Findings::new(
        vec![
            banded("a.jl", Band::Ok),
            banded("b.jl", Band::Warn),
            accepted,
            banded("c.jl", Band::High),
            banded("d.jl", Band::Warn),
            banded("e.jl", Band::High),
        ],
        Vec::new(),
    )
    .with_skipped_scripts(vec![skipped("todo_left")]);
    let ordered = fs.most_severe_first();
    let read: Vec<(&str, Band, bool)> = ordered
        .iter()
        .map(|f| (f.locations[0].file.as_str(), f.absolute, f.suppressed))
        .collect();
    assert_eq!(
        read,
        [
            ("c.jl", Band::High, false),
            ("e.jl", Band::High, false),
            ("b.jl", Band::Warn, false),
            ("d.jl", Band::Warn, false),
            ("a.jl", Band::Ok, false),
            ("a.jl", Band::High, true),
        ]
    );
    assert_eq!(ordered.skipped_scripts().len(), 1);
}
