//! The diagnostics the server publishes under its default options, as plain text for a
//! reader with no language client: one line per diagnostic, built by the same code that
//! builds the published messages, so the two never disagree.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{Findings, relative_slashed};
use lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString};

use crate::diagnostics::{FileDiagnostics, Scan, Shown, add_findings, settle};
use crate::message::Limits;

/// One diagnostic as text: the file it sits on, as the scan read it, its finding's metric,
/// the line itself, and the `path:line:metric` identifier that names its finding to
/// `explain`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticLine {
    pub file: PathBuf,
    pub metric: String,
    pub text: String,
    pub id: String,
}

/// Every diagnostic `shown` admits as `<path>:<line>:<column>: <severity>: <message>
/// [<metric>]`, the path relative to `root`, line and column 1-based, most severe first,
/// and within one severity file by file in the order the server publishes them. The
/// server's default, [`Shown::default`], is band-fired, unsuppressed findings. Ranges are
/// read from each file's text on disk, and each band-fired message states the limit
/// `limits` sets in its file.
pub fn diagnostic_lines(
    findings: &Findings,
    root: &Path,
    limits: Limits<'_>,
    shown: Shown,
) -> Vec<DiagnosticLine> {
    let files: BTreeSet<PathBuf> = findings
        .iter()
        .flat_map(|f| &f.locations)
        .map(|l| PathBuf::from(&l.file))
        .collect();
    let texts: HashMap<PathBuf, String> = files
        .into_iter()
        .filter_map(|p| fs::read_to_string(&p).ok().map(|t| (p, t)))
        .collect();
    let source = |p: &Path| texts.get(p).map(String::as_str);
    let mut out = FileDiagnostics::new();
    let scan = Scan {
        root,
        limits,
        source: &source,
    };
    add_findings(findings, &scan, shown, &mut out);
    settle(&mut out);
    let mut lines: Vec<(Option<DiagnosticSeverity>, DiagnosticLine)> = out
        .iter()
        .flat_map(|(path, ds)| {
            let shown = relative_slashed(path, root);
            ds.iter().map(move |d| (d.severity, line(path, &shown, d)))
        })
        .collect();
    lines.sort_by_key(|(severity, _)| *severity);
    lines.into_iter().map(|(_, l)| l).collect()
}

fn line(file: &Path, path: &str, d: &Diagnostic) -> DiagnosticLine {
    let severity = match d.severity {
        Some(DiagnosticSeverity::ERROR) => "error",
        Some(DiagnosticSeverity::WARNING) => "warning",
        Some(DiagnosticSeverity::HINT) => "hint",
        _ => "info",
    };
    let metric = match &d.code {
        Some(NumberOrString::String(s)) => s.clone(),
        Some(NumberOrString::Number(n)) => n.to_string(),
        None => String::new(),
    };
    let start = d.range.start;
    DiagnosticLine {
        file: file.to_owned(),
        text: format!(
            "{path}:{}:{}: {severity}: {} [{metric}]",
            start.line + 1,
            start.character + 1,
            d.message
        ),
        id: format!("{path}:{}:{metric}", start.line + 1),
        metric,
    }
}

#[cfg(test)]
mod tests {
    use deadhead_core::{Band, Config, Finding, FindingKind, Location};
    use tempfile::TempDir;

    use super::*;

    fn finding(metric: &str, absolute: Band, locations: Vec<Location>) -> Finding {
        Finding {
            metric: metric.to_owned(),
            kind: FindingKind::Scalar,
            value: Some(9),
            absolute,
            percentile: Some(1.0),
            suppressed: false,
            locations,
            distance: None,
        }
    }

    /// Findings at `at` of each band, and one suppressed.
    fn one_of_each_severity(at: &str) -> Findings {
        let unused = Location {
            label: "label".to_owned(),
            column: 20,
            ..Location::new(at, 1, "double")
        };
        let mut muted = finding("nesting_depth", Band::High, vec![Location::new(at, 1, "")]);
        muted.suppressed = true;
        Findings::new(
            vec![
                finding("unused_parameter", Band::High, vec![unused]),
                finding(
                    "cyclomatic",
                    Band::Warn,
                    vec![Location::new(at, 1, "double")],
                ),
                finding(
                    "function_length",
                    Band::Ok,
                    vec![Location::new(at, 1, "double")],
                ),
                muted,
            ],
            Vec::new(),
        )
    }

    #[test]
    fn a_line_reads_as_the_published_diagnostic() {
        let dir = TempDir::new().unwrap();
        let src = dir.path().join("src");
        fs::create_dir(&src).unwrap();
        let file = src.join("c.ts");
        fs::write(&file, "function double(x, label) {\n  return x;\n}\n").unwrap();
        let findings = one_of_each_severity(file.to_str().unwrap());
        let out = diagnostic_lines(
            &findings,
            dir.path(),
            Limits::corpus(&Config::default()),
            Shown::default(),
        );
        let mut published = FileDiagnostics::new();
        let text = fs::read_to_string(&file).unwrap();
        let source = |_: &Path| Some(text.as_str());
        let config = Config::default();
        let scan = Scan {
            root: dir.path(),
            limits: Limits::corpus(&config),
            source: &source,
        };
        add_findings(&findings, &scan, Shown::default(), &mut published);
        settle(&mut published);
        let messages: Vec<&str> = published[&file]
            .iter()
            .map(|d| d.message.as_str())
            .collect();
        let texts: Vec<&str> = out.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                format!("src/c.ts:1:20: error: {} [unused_parameter]", messages[1]),
                format!("src/c.ts:1:1: warning: {} [cyclomatic]", messages[0]),
            ],
            "errors first, and percentile-only and suppressed findings stay out, as the \
             server leaves them out"
        );
    }

    #[test]
    fn each_line_names_its_site_as_explain_takes_it() {
        let dir = TempDir::new().unwrap();
        let (a, b) = (dir.path().join("a.jl"), dir.path().join("b.jl"));
        fs::write(&a, "f(x) = x\n").unwrap();
        fs::write(&b, "\ng(x) = x\n").unwrap();
        let mut clone = finding(
            "duplicate",
            Band::High,
            vec![
                Location::new(a.to_str().unwrap(), 1, "f"),
                Location::new(b.to_str().unwrap(), 2, "g"),
            ],
        );
        clone.distance = Some(1);
        let findings = Findings::new(vec![clone], Vec::new());
        let out = diagnostic_lines(
            &findings,
            dir.path(),
            Limits::corpus(&Config::default()),
            Shown::default(),
        );
        let ids: Vec<(&Path, &str)> = out
            .iter()
            .map(|l| (l.file.as_path(), l.id.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                (a.as_path(), "a.jl:1:duplicate"),
                (b.as_path(), "b.jl:2:duplicate")
            ]
        );
        assert!(out[1].text.starts_with("b.jl:2:1: error: g: "), "{out:?}");
    }

    #[test]
    fn lines_go_most_severe_first_across_files() {
        let dir = TempDir::new().unwrap();
        let (a, b) = (dir.path().join("a.jl"), dir.path().join("b.jl"));
        fs::write(&a, "f(x) = x\n").unwrap();
        fs::write(&b, "g(x) = x\n").unwrap();
        let at = |p: &Path, unit: &str| vec![Location::new(p.to_str().unwrap(), 1, unit)];
        let findings = Findings::new(
            vec![
                finding("cyclomatic", Band::Warn, at(&a, "f")),
                finding("nesting_depth", Band::High, at(&b, "g")),
                finding("function_length", Band::Warn, at(&b, "g")),
            ],
            Vec::new(),
        );
        let out = diagnostic_lines(
            &findings,
            dir.path(),
            Limits::corpus(&Config::default()),
            Shown::default(),
        );
        let ids: Vec<&str> = out.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "b.jl:1:nesting_depth",
                "a.jl:1:cyclomatic",
                "b.jl:1:function_length"
            ]
        );
    }
}
