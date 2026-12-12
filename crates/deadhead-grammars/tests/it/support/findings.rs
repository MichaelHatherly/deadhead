//! Reading the findings a pass or a scan reports.

use std::path::Path;

use deadhead_core::{AnalyzeRequest, ConfigChoice, Finding, Location, analyze};
use deadhead_grammars::Registry;
use deadhead_testkit::scan;

/// The one finding in `found`.
#[track_caller]
pub fn only(found: Vec<Finding>) -> Finding {
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

/// Each `(a, b)` of `items` as owned strings.
pub fn owned_pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|&(a, b)| (a.to_owned(), b.to_owned()))
        .collect()
}

/// `read` of each of `f`'s locations, in order.
pub fn at<'a, T>(f: &'a Finding, read: impl Fn(&'a Location) -> T) -> Vec<T> {
    f.locations.iter().map(read).collect()
}

/// The `metric` findings a scan of `dir` under `config` reports.
pub fn scanned(dir: &Path, config: ConfigChoice, metric: &str) -> Vec<Finding> {
    let req = AnalyzeRequest {
        config,
        ..scan::request(&[dir])
    };
    with_metric(&analyze(&req, &Registry::new()).unwrap().findings, metric)
}

/// The findings of `found` that report `metric`.
pub fn with_metric<'a>(found: impl IntoIterator<Item = &'a Finding>, metric: &str) -> Vec<Finding> {
    found
        .into_iter()
        .filter(|f| f.metric == metric)
        .cloned()
        .collect()
}

/// The `(unit, line)` of each of `f`'s locations, in order.
pub fn unit_lines(f: &Finding) -> Vec<(&str, usize)> {
    at(f, |l| (l.unit.as_str(), l.line))
}

/// Asserts `found` holds no finding.
#[track_caller]
pub fn assert_none(found: &[Finding]) {
    assert_eq!(found, [] as [Finding; 0]);
}

/// Asserts `found` holds a finding, since a test that compares nothing proves nothing.
#[track_caller]
pub fn assert_some(found: &[Finding]) {
    assert_ne!(found, [] as [Finding; 0]);
}
