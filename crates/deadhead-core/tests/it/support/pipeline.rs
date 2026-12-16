//! The per-file path of a scan over in-memory sources: measure every file, build the
//! baseline from all of them, then score each file against it.

#![allow(dead_code, reason = "each test binary uses a different part")]

use deadhead_core::{
    BaselinePartial, Finding, LanguageBands, RuleSet, Scan, findings_for, measure_file,
    suppressions,
};

use super::indexed::Indexed;

/// Findings for `files`, each a path and its indexed source, under `rules` at `cut`.
pub fn analyze(files: &[(&str, &Indexed)], rules: &RuleSet, cut: f64) -> Vec<Finding> {
    let measures: Vec<_> = files
        .iter()
        .map(|(_, i)| measure_file(&i.view(), rules).unwrap())
        .collect();
    let mut partial = BaselinePartial::default();
    for ((_, i), m) in files.iter().zip(&measures) {
        partial.add_samples(i.language, &i.view(), rules, m);
    }
    let baseline = partial.finish();
    let ranking = baseline.ranking(cut);
    let mut out = Vec::new();
    for ((path, i), m) in files.iter().zip(&measures) {
        let directives = suppressions(&i.view(), path, rules, &[]).directives;
        out.extend(findings_for(&Scan {
            file: path,
            language: i.language,
            dialect: None,
            language_bands: &LanguageBands::default(),
            view: i.view(),
            rules,
            measures: m,
            ranking: Some(&ranking),
            within: None,
            directives: &directives,
        }));
    }
    out
}

/// [`analyze`] over one file at the default cut.
pub fn analyze_one(path: &str, i: &Indexed, rules: &RuleSet) -> Vec<Finding> {
    analyze(&[(path, i)], rules, 0.95)
}
