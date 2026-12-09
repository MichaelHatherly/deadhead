use std::collections::BTreeMap;

use deadhead_core::{Band, Finding, FindingKind, Findings, Location};

use super::{CorpusCounts, Snapshot, count, diff, parse, render};

fn finding(metric: &str, suppressed: bool) -> Finding {
    Finding {
        metric: metric.to_owned(),
        kind: FindingKind::Flag,
        value: None,
        absolute: Band::Warn,
        percentile: None,
        suppressed,
        locations: vec![Location::new("a.rs", 1, "f")],
        distance: None,
    }
}

fn corpus(commit: &str, metrics: &[(&str, usize)]) -> CorpusCounts {
    CorpusCounts {
        commit: commit.to_owned(),
        metrics: metrics.iter().map(|&(m, n)| (m.to_owned(), n)).collect(),
    }
}

#[test]
fn count_tallies_each_metric_suppressed_findings_included() {
    let findings = Findings::new(
        vec![
            finding("duplicate", false),
            finding("empty_catch", true),
            finding("duplicate", true),
        ],
        Vec::new(),
    );
    let want: BTreeMap<String, usize> =
        [("duplicate".to_owned(), 2), ("empty_catch".to_owned(), 1)].into();
    assert_eq!(count(&findings), want);
}

#[test]
fn render_then_parse_round_trips() {
    let snapshot: Snapshot = [
        ("zod".to_owned(), corpus("abc", &[("npath", 3), ("hub", 1)])),
        ("clap".to_owned(), corpus("def", &[("duplicate", 12)])),
    ]
    .into();
    let text = render(&snapshot);
    assert!(
        text.contains("clap\tcommit\tdef\nclap\tduplicate\t12\n"),
        "{text}"
    );
    assert_eq!(parse(&text).unwrap(), snapshot);
}

#[test]
fn parse_rejects_a_malformed_line() {
    assert!(parse("clap\tduplicate\n").is_err());
    assert!(parse("clap\tduplicate\tmany\n").is_err());
}

#[test]
fn diff_names_each_moved_count_and_a_moved_corpus() {
    let was: Snapshot = [(
        "clap".to_owned(),
        corpus("abc", &[("npath", 3), ("hub", 1)]),
    )]
    .into();
    let now: Snapshot = [
        (
            "clap".to_owned(),
            corpus("abc", &[("npath", 4), ("duplicate", 2)]),
        ),
        ("zod".to_owned(), corpus("fed", &[])),
    ]
    .into();
    assert_eq!(
        diff(&was, &now),
        [
            "clap\tduplicate\t0 -> 2",
            "clap\thub\t1 -> 0",
            "clap\tnpath\t3 -> 4",
            "zod: corpus at fed where the snapshot read nothing",
        ]
    );
    assert_eq!(diff(&was, &was), [] as [std::string::String; 0]);
}
