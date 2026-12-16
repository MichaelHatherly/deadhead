//! Findings and scan warnings as LSP diagnostics, grouped by the file they sit on.
//!
//! A finding sits on its anchor, the site the text report prints it at, and links every
//! other site as related information. A clone cluster's sites are copies of one another,
//! none more the finding's home than the rest, so a finding with a clone distance sits on
//! every site. A suppressed finding is published only when the client asks, at hint
//! severity and marked; otherwise the server leaves it out, as the text report prints only
//! the count, and the JSON report keeps it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use deadhead_core::{AnalyzeWarning, Band, Finding, Findings, Location};
use lsp_types::{
    Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, NumberOrString, Position, Range,
};
use serde_json::json;

use crate::message::{Limits, diagnostic_message};
use crate::uri::path_to_uri;

/// Diagnostics by the file they sit on.
pub type FileDiagnostics = BTreeMap<PathBuf, Vec<Diagnostic>>;

const SOURCE: &str = "deadhead";

/// Which findings the server publishes beyond those an absolute band fires, as the
/// client's `initializationOptions` chose.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shown {
    /// Findings fired by their corpus percentile alone, at the `ok` band.
    pub percentile_only: bool,
    /// Findings a `deadhead-ignore` directive accepted, at hint severity.
    pub suppressed: bool,
}

impl Shown {
    fn shows(self, f: &Finding) -> bool {
        (self.percentile_only || f.band_fired()) && (self.suppressed || !f.suppressed)
    }
}

/// The scan findings came from: the root it names other sites' paths under, the limits a
/// message states, and `source`, each file's text as the scan read it.
pub struct Scan<'a, F> {
    pub root: &'a Path,
    pub limits: Limits<'a>,
    pub source: &'a F,
}

/// Adds the diagnostics of every finding `shown` admits to `out`, ranging each over its
/// site in the text `scan` read, naming other sites by their path under its root and
/// stating the limits its config sets.
pub fn add_findings<'s, F: Fn(&Path) -> Option<&'s str>>(
    findings: &Findings,
    scan: &Scan<'_, F>,
    shown: Shown,
    out: &mut FileDiagnostics,
) {
    for f in findings.iter().filter(|f| shown.shows(f)) {
        let sites = if f.distance.is_some() {
            f.locations.len()
        } else {
            f.locations.len().min(1)
        };
        for at in 0..sites {
            let site = &f.locations[at];
            let path = PathBuf::from(&site.file);
            let diagnostic = finding_diagnostic(f, at, scan);
            out.entry(path).or_default().push(diagnostic);
        }
    }
}

fn finding_diagnostic<'s, F: Fn(&Path) -> Option<&'s str>>(
    f: &Finding,
    at: usize,
    scan: &Scan<'_, F>,
) -> Diagnostic {
    let source = scan.source;
    let site = &f.locations[at];
    let related: Vec<DiagnosticRelatedInformation> = f
        .locations
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != at)
        .map(|(_, other)| DiagnosticRelatedInformation {
            location: lsp_types::Location {
                uri: path_to_uri(Path::new(&other.file)),
                range: site_range(source(Path::new(&other.file)), other),
            },
            message: related_message(other),
        })
        .collect();
    Diagnostic {
        range: site_range(source(Path::new(&site.file)), site),
        severity: Some(severity(f)),
        code: Some(NumberOrString::String(f.metric.clone())),
        source: Some(SOURCE.to_owned()),
        message: diagnostic_message(f, at, scan.root, &scan.limits),
        related_information: (!related.is_empty()).then_some(related),
        data: f.suppressed.then(|| json!({ "suppressed": true })),
        ..Diagnostic::default()
    }
}

/// An error is a finding the gate fails on, the active high band, built-in flags included;
/// warn band a warning, a reading fired by its percentile alone information, and a
/// suppressed finding a hint.
fn severity(f: &Finding) -> DiagnosticSeverity {
    if f.suppressed {
        return DiagnosticSeverity::HINT;
    }
    match f.absolute {
        Band::High => DiagnosticSeverity::ERROR,
        Band::Warn => DiagnosticSeverity::WARNING,
        Band::Ok => DiagnosticSeverity::INFORMATION,
    }
}

/// Puts each file's diagnostics in one order, by range, then code, then message, so a file
/// whose diagnostics did not change compares equal to what was last published.
pub fn settle(out: &mut FileDiagnostics) {
    let code = |d: &Diagnostic| match &d.code {
        Some(NumberOrString::String(s)) => s.clone(),
        Some(NumberOrString::Number(n)) => n.to_string(),
        None => String::new(),
    };
    for ds in out.values_mut() {
        ds.sort_by(|x, y| {
            let at = |d: &Diagnostic| (d.range.start, d.range.end);
            at(x)
                .cmp(&at(y))
                .then_with(|| code(x).cmp(&code(y)))
                .then_with(|| x.message.cmp(&y.message))
        });
    }
}

fn related_message(loc: &Location) -> String {
    if !loc.label.is_empty() {
        loc.label.clone()
    } else if !loc.unit.is_empty() {
        format!("also at {}", loc.unit)
    } else {
        "also here".to_owned()
    }
}

/// Adds a diagnostic for each scan warning that names a file: a skipped or opted-in script
/// on the repo config that declared it (`config`), a library holding nothing to compare on
/// that config too, a config file the cascade passed over on its first line, an unknown
/// config key on the config file it sits in, and a directive
/// naming no metric on its line. `read` reads a file's text.
pub fn add_warnings(
    warnings: &[AnalyzeWarning],
    config: &Path,
    read: &impl Fn(&Path) -> Option<String>,
    out: &mut FileDiagnostics,
) {
    for w in warnings {
        if let AnalyzeWarning::UnknownMetric(u) = w {
            let path = PathBuf::from(&u.file);
            let range = line_range(read(&path).as_deref(), u.line);
            out.entry(path).or_default().push(warning(
                range,
                DiagnosticSeverity::WARNING,
                u.to_string(),
            ));
            continue;
        }
        let Some((path, needle, severity, message)) = located(w, config) else {
            continue;
        };
        let text = read(&path);
        let line = text.as_deref().map_or(1, |t| line_naming(t, &needle));
        let range = line_range(text.as_deref(), line);
        out.entry(path)
            .or_default()
            .push(warning(range, severity, message));
    }
}

/// A warning that sits on the line of a file naming a needle: the file, the needle, the
/// severity and the message. `None` for a warning placed by line, or not placed at all.
fn located(
    w: &AnalyzeWarning,
    config: &Path,
) -> Option<(PathBuf, String, DiagnosticSeverity, String)> {
    Some(match w {
        AnalyzeWarning::SkippedScript(s) => (
            config.to_owned(),
            script_needle(&s.script),
            DiagnosticSeverity::WARNING,
            s.to_string(),
        ),
        AnalyzeWarning::OptedInScript(s) => (
            config.to_owned(),
            script_needle(&s.script),
            DiagnosticSeverity::INFORMATION,
            s.to_string(),
        ),
        AnalyzeWarning::EmptyLibrary(l) => (
            config.to_owned(),
            l.library.clone(),
            DiagnosticSeverity::WARNING,
            l.to_string(),
        ),
        AnalyzeWarning::IgnoredConfig(c) => (
            c.path.clone(),
            String::new(),
            DiagnosticSeverity::WARNING,
            c.to_string(),
        ),
        AnalyzeWarning::Config(c) => (
            c.source.clone(),
            c.name.clone(),
            DiagnosticSeverity::WARNING,
            c.to_string(),
        ),
        _ => return None,
    })
}

fn warning(range: Range, severity: DiagnosticSeverity, message: String) -> Diagnostic {
    Diagnostic {
        range,
        severity: Some(severity),
        source: Some(SOURCE.to_owned()),
        message,
        ..Diagnostic::default()
    }
}

/// What a config line naming `script` contains: its file name.
fn script_needle(script: &Path) -> String {
    script
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The 1-based line of `text` that first contains `needle`, else the first.
fn line_naming(text: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 1;
    }
    text.lines()
        .position(|l| l.contains(needle))
        .map_or(1, |i| i + 1)
}

/// A site's range in `text`: from its column, when it has one, else the line's first
/// non-blank character, to the end of its label when the label is the text found there, else
/// to the end of the line.
fn site_range(text: Option<&str>, site: &Location) -> Range {
    let whole = line_range(text, site.line);
    let Some(content) = text.and_then(|t| t.lines().nth(site.line.saturating_sub(1))) else {
        return whole;
    };
    let Some(before) = site.column.checked_sub(1).and_then(|c| content.get(..c)) else {
        return whole;
    };
    let start = Position::new(whole.start.line, utf16(before));
    let rest = &content[before.len()..];
    let end = if !site.label.is_empty() && rest.starts_with(&site.label) {
        Position::new(whole.start.line, start.character + utf16(&site.label))
    } else {
        whole.end
    };
    Range::new(start, end)
}

fn utf16(s: &str) -> u32 {
    u32::try_from(s.encode_utf16().count()).unwrap_or(u32::MAX)
}

/// 1-based `line` of `text` as a range from its first non-blank character to its end, in
/// UTF-16 code units as LSP counts them by default; the line's start when the text is
/// unknown or shorter.
pub fn line_range(text: Option<&str>, line: usize) -> Range {
    let row = line.saturating_sub(1);
    let row32 = u32::try_from(row).unwrap_or(u32::MAX);
    let at = |character| Position::new(row32, character);
    let Some(content) = text.and_then(|t| t.lines().nth(row)) else {
        return Range::new(at(0), at(0));
    };
    let trimmed = content.trim_end_matches('\r');
    let indent = trimmed.len() - trimmed.trim_start().len();
    Range::new(at(utf16(&trimmed[..indent])), at(utf16(trimmed)))
}

#[cfg(test)]
mod tests {
    use deadhead_core::{
        Config, EmptyLibrary, FindingKind, IgnoredConfig, ScriptNote, ScriptNoteKind,
        UnknownMetric, resolve_profiles,
    };
    use deadhead_grammars::Registry;

    use super::*;

    fn flag(metric: &str, site: Location) -> Finding {
        Finding {
            kind: FindingKind::Flag,
            value: None,
            ..finding(metric, Band::High, vec![site])
        }
    }

    fn finding(metric: &str, absolute: Band, locations: Vec<Location>) -> Finding {
        Finding {
            metric: metric.to_owned(),
            kind: FindingKind::Scalar,
            value: Some(9),
            absolute,
            percentile: None,
            suppressed: false,
            locations,
            distance: None,
        }
    }

    const ROOT: &str = "/w";
    const A: &str = "/w/a.jl";
    const B: &str = "/w/b.jl";
    const C: &str = "/w/src/c.ts";
    const A_TEXT: &str = "x = 1\n  function f(é)\n";
    const C_TEXT: &str = "function double(é, label) {\n  const unused = 5;\n}\n";

    fn source(path: &Path) -> Option<&'static str> {
        [(A, A_TEXT), (C, C_TEXT)]
            .into_iter()
            .find(|(p, _)| path == Path::new(p))
            .map(|(_, text)| text)
    }

    fn diagnostics(findings: Vec<Finding>, shown: Shown) -> FileDiagnostics {
        let mut out = FileDiagnostics::new();
        let findings = Findings::new(findings, Vec::new());
        let config = Config::default();
        let scan = Scan {
            root: Path::new(ROOT),
            limits: Limits::corpus(&config),
            source: &source,
        };
        add_findings(&findings, &scan, shown, &mut out);
        out
    }

    #[test]
    fn a_finding_sits_on_its_anchor_with_the_band_as_severity() {
        let mut fs = Vec::new();
        for band in [Band::High, Band::Warn, Band::Ok] {
            fs.push(finding("cyclomatic", band, vec![Location::new(A, 2, "f")]));
        }
        let mut muted = finding("nesting_depth", Band::High, vec![Location::new(A, 2, "f")]);
        muted.suppressed = true;
        fs.push(muted);
        let all = Shown {
            percentile_only: true,
            suppressed: true,
        };
        let out = diagnostics(fs, all);
        let got = &out[Path::new(A)];
        let severities: Vec<_> = got.iter().map(|d| d.severity.unwrap()).collect();
        assert_eq!(
            severities,
            [
                DiagnosticSeverity::INFORMATION,
                DiagnosticSeverity::WARNING,
                DiagnosticSeverity::ERROR,
                DiagnosticSeverity::HINT,
            ]
        );
        let d = &got[2];
        assert_eq!(d.code, Some(NumberOrString::String("cyclomatic".into())));
        assert_eq!(d.message, "f: cyclomatic 9 (high)");
        assert_eq!(got[0].message, "f: cyclomatic 9 (ok)");
        assert_eq!(
            d.range,
            Range::new(Position::new(1, 2), Position::new(1, 15))
        );
        assert!(got[3].message.ends_with("(suppressed by deadhead-ignore)"));
        assert_eq!(got[3].data, Some(json!({ "suppressed": true })));
    }

    #[test]
    fn a_percentile_only_finding_is_published_only_when_asked() {
        let mut ranked = finding("function_length", Band::Ok, vec![Location::new(A, 2, "f")]);
        ranked.percentile = Some(1.0);
        assert!(diagnostics(vec![ranked.clone()], Shown::default()).is_empty());
        let shown = Shown {
            percentile_only: true,
            ..Shown::default()
        };
        assert_eq!(diagnostics(vec![ranked], shown)[Path::new(A)].len(), 1);
    }

    #[test]
    fn a_suppressed_finding_is_published_only_when_asked() {
        let mut muted = finding("nesting_depth", Band::High, vec![Location::new(A, 2, "f")]);
        muted.suppressed = true;
        assert!(diagnostics(vec![muted.clone()], Shown::default()).is_empty());
        let shown = Shown {
            suppressed: true,
            ..Shown::default()
        };
        let out = diagnostics(vec![muted], shown);
        assert_eq!(
            out[Path::new(A)][0].severity,
            Some(DiagnosticSeverity::HINT)
        );
    }

    #[test]
    fn a_multi_site_finding_links_its_other_sites() {
        let back_edge = finding(
            "back_edge",
            Band::Warn,
            vec![
                Location::new(A, 1, ""),
                Location {
                    label: "names g".to_owned(),
                    ..Location::new(B, 4, "h")
                },
            ],
        );
        let mut clone = finding(
            "duplicate",
            Band::Warn,
            vec![Location::new(A, 2, "f"), Location::new(B, 7, "g")],
        );
        clone.distance = Some(1);
        let out = diagnostics(vec![back_edge, clone], Shown::default());
        let on_a = &out[Path::new(A)];
        assert_eq!(on_a.len(), 2);
        let back_edge = on_a
            .iter()
            .find(|d| d.message.contains("back_edge"))
            .unwrap();
        assert_eq!(
            back_edge.message, "back_edge 9 (warn); also at b.jl h (names g)",
            "a client that drops related information still reads the other sites"
        );
        let related = back_edge.related_information.as_ref().unwrap();
        assert_eq!(related.len(), 1);
        assert_eq!(related[0].message, "names g");
        assert_eq!(related[0].location.uri, path_to_uri(Path::new(B)));
        assert_eq!(related[0].location.range.start.line, 3);
        let on_b = &out[Path::new(B)];
        assert_eq!(
            on_b.len(),
            1,
            "a clone sits on every copy, a back edge on its anchor"
        );
        assert_eq!(
            on_b[0].message,
            "g: duplicated in 9 places (warn), copies in the same directory; also at a.jl f"
        );
        let to_a = &on_b[0].related_information.as_ref().unwrap()[0];
        assert_eq!(to_a.message, "also at f");
    }

    #[test]
    fn a_flag_on_a_binding_names_it_and_ranges_over_it() {
        let site = |line, column, label: &str| Location {
            label: label.to_owned(),
            column,
            within: "double".to_owned(),
            ..Location::new(C, line, "")
        };
        let param = flag("unused_parameter", site(1, 21, "label"));
        let local = flag("unused_local", site(2, 9, "unused"));
        let out = diagnostics(vec![param, local], Shown::default());
        let got = &out[Path::new(C)];
        assert_eq!(got[0].message, "double: unused_parameter label (high)");
        assert_eq!(
            got[0].range,
            Range::new(Position::new(0, 19), Position::new(0, 24)),
            "a byte column read as UTF-16 past the two-byte é"
        );
        assert_eq!(got[1].message, "double: unused_local unused (high)");
        assert_eq!(
            got[1].range,
            Range::new(Position::new(1, 8), Position::new(1, 14))
        );
    }

    /// A flag on a caught variable, a flag on a unit, a scalar, and a finding labelling
    /// both of its sites.
    fn one_finding_of_each_shape() -> Vec<Finding> {
        let held = |label: &str| Location {
            label: label.to_owned(),
            column: 3,
            within: "tryParseJson".to_owned(),
            ..Location::new(C, 2, "")
        };
        let misplaced = finding(
            "misplaced",
            Band::High,
            vec![
                Location {
                    label: "most referenced: to_cents".to_owned(),
                    ..Location::new(A, 2, "checkout")
                },
                Location {
                    label: "names to_cents".to_owned(),
                    ..Location::new(B, 4, "to_cents")
                },
            ],
        );
        vec![
            flag("empty_catch", held("err")),
            flag("empty_body", Location::new(B, 3, "stub")),
            finding(
                "cyclomatic",
                Band::Warn,
                vec![Location::new(A, 1, "classify")],
            ),
            misplaced,
        ]
    }

    // An agent reads one line per finding, so every rule's reads alike: the unit, or the
    // callable holding a flag, then the metric and what it measured or names, then the band.
    // A flag's subject reads as a phrase, so a caught variable is not a stray token. A
    // label sits in parentheses, never brackets, which a client uses for the code.
    #[test]
    fn every_message_names_its_unit_then_the_metric_and_its_subject() {
        let fs = one_finding_of_each_shape();
        let mut messages: Vec<String> = diagnostics(fs, Shown::default())
            .into_values()
            .flatten()
            .map(|d| d.message)
            .collect();
        messages.sort();
        assert_eq!(
            messages,
            [
                "checkout: misplaced 9 (high), most referenced: to_cents; also at b.jl to_cents \
                 (names to_cents)",
                "classify: cyclomatic 9 (warn)",
                "stub: empty_body (high)",
                "tryParseJson: empty_catch discards err (high)",
            ]
        );
        assert!(
            messages
                .iter()
                .all(|m| !m.contains("  ") && !m.contains('['))
        );
    }

    // An agent told only `cognitive_complexity 42 (high)` cannot tell how far to refactor, so
    // a band-fired finding states the limit it reached, read from the scan's own config so a
    // `.deadhead.toml` override shows.
    #[test]
    fn a_band_fired_finding_states_the_limit_it_reached() {
        let config = Config::from_toml(
            "[bands]\ncognitive_complexity = [10, 30]\n",
            Path::new("/w/.deadhead.toml"),
        )
        .unwrap()
        .config;
        let at = |line| vec![Location::new(A, line, "classify")];
        let scalar = |metric: &str, value, band| Finding {
            value: Some(value),
            ..finding(metric, band, at(1))
        };
        let mut ranked = scalar("function_length", 40, Band::Ok);
        ranked.percentile = Some(0.97);
        let fs = vec![
            scalar("cognitive_complexity", 42, Band::High),
            scalar("nesting_depth", 5, Band::Warn),
            ranked,
            // Reported below the band its value reaches, as a wide back edge is.
            scalar("back_edge", 99, Band::Warn),
            flag("empty_catch", Location::new(A, 3, "f")),
        ];
        let findings = Findings::new(fs, Vec::new());
        let shown = Shown {
            percentile_only: true,
            ..Shown::default()
        };
        let mut out = FileDiagnostics::new();
        let scan = Scan {
            root: Path::new(ROOT),
            limits: Limits::corpus(&config),
            source: &source,
        };
        add_findings(&findings, &scan, shown, &mut out);
        let mut messages: Vec<&str> = out[Path::new(A)].iter().map(|d| &*d.message).collect();
        messages.sort_unstable();
        assert_eq!(
            messages,
            [
                "classify: back_edge 99 (warn)",
                "classify: cognitive_complexity 42 (high ≥ 30)",
                "classify: function_length 40 (ok, p97)",
                "classify: nesting_depth 5 (warn ≥ 4)",
                "f: empty_catch (high)",
            ]
        );
    }

    // A `[bands.tsx]` table judges `.tsx` units alone, so only their messages state its limit.
    #[test]
    fn a_finding_states_the_limit_of_its_files_language_and_dialect() {
        let config = Config::from_toml(
            "[bands]\ncognitive_complexity = [10, 30]\n[bands.tsx]\ncognitive_complexity = [20, 40]\n",
            Path::new("/w/.deadhead.toml"),
        )
        .unwrap()
        .config;
        let registry = Registry::new();
        let profiles = resolve_profiles(&config, &registry).unwrap();
        let at = |file: &str| Finding {
            value: Some(42),
            ..finding(
                "cognitive_complexity",
                Band::High,
                vec![Location::new(file, 1, "classify")],
            )
        };
        let files = ["/w/panel.tsx", "/w/logic.ts", "/w/logic.py"];
        let mut out = FileDiagnostics::new();
        let scan = Scan {
            root: Path::new(ROOT),
            limits: Limits {
                config: &config,
                files: &profiles,
            },
            source: &|_: &Path| None,
        };
        add_findings(
            &Findings::new(files.map(at).to_vec(), Vec::new()),
            &scan,
            Shown::default(),
            &mut out,
        );
        let message = |file: &str| out[Path::new(file)][0].message.clone();
        assert_eq!(
            files.map(message),
            [
                "classify: cognitive_complexity 42 (high ≥ 40)",
                "classify: cognitive_complexity 42 (high ≥ 30)",
                "classify: cognitive_complexity 42 (high ≥ 30)",
            ]
        );
    }

    // `duplicate 2 (high) within one directory` read as a score of 2 with a qualifier only a
    // reader of the docs could place; the message says how many copies there are and where.
    #[test]
    fn a_duplicate_says_how_many_copies_and_how_far_apart() {
        let read = |distance| {
            let mut clone = finding(
                "duplicate",
                Band::High,
                vec![
                    Location::new(A, 1, "formatInvoice"),
                    Location::new(B, 1, "formatInvoice"),
                ],
            );
            clone.value = Some(2);
            clone.distance = Some(distance);
            diagnostics(vec![clone], Shown::default())[Path::new(A)][0]
                .message
                .clone()
        };
        assert_eq!(
            read(1),
            "formatInvoice: duplicated in 2 places (high), copies in the same directory; \
             also at b.jl formatInvoice"
        );
        assert!(read(0).contains("(high), copies in the same file;"));
        assert!(read(2).contains("(high), copies in neighbouring directories;"));
        assert!(read(3).contains("(high), copies in distant parts of the codebase;"));
    }

    #[test]
    fn a_sited_flag_without_a_name_ranges_from_its_column_to_the_line_end() {
        let site = Location {
            column: 10,
            ..Location::new(C, 1, "")
        };
        let out = diagnostics(
            vec![finding("empty_catch", Band::High, vec![site])],
            Shown::default(),
        );
        let range = out[Path::new(C)][0].range;
        assert_eq!(range, Range::new(Position::new(0, 9), Position::new(0, 27)));
    }

    // low_cohesion reads a file, so its message says so rather than reading as a complaint
    // about the unit it happens to sit on, and names each group by the unit leading it.
    #[test]
    fn a_file_level_finding_speaks_for_the_file() {
        let groups = [
            (1, "parsePort"),
            (9, "readJson"),
            (17, "double"),
            (21, "clamp"),
        ];
        let sites = groups.map(|(l, u)| Location::new(C, l, u)).to_vec();
        let mut cohesion = finding("low_cohesion", Band::Warn, sites);
        cohesion.value = Some(4);
        let hub = finding("hub", Band::Warn, vec![Location::new(A, 1, "")]);
        let out = diagnostics(vec![cohesion, hub], Shown::default());
        let on_c = &out[Path::new(C)];
        assert_eq!(on_c.len(), 1);
        assert_eq!(
            on_c[0].message,
            "src/c.ts: low_cohesion 4 (warn ≥ 4) for the whole file: 4 groups of units that \
             share no file-local name, led by parsePort, readJson, double, clamp"
        );
        assert_eq!(
            out[Path::new(A)][0].message,
            "a.jl: hub 9 (warn) for the whole file"
        );
    }

    // An Error is exactly what `deadhead check --check` fails on, the active high floor, so a
    // flag and a high-band scalar read alike and the editor never shows a warning the gate
    // rejects.
    #[test]
    fn an_error_is_a_finding_the_gate_fails_on() {
        let at = |line| vec![Location::new(A, line, "f")];
        let flag = Finding {
            kind: FindingKind::Flag,
            value: None,
            ..finding("unused_local", Band::High, at(1))
        };
        let mut ranked = finding("cyclomatic", Band::Ok, at(2));
        ranked.percentile = Some(0.99);
        let mut muted = finding("nesting_depth", Band::High, at(3));
        muted.suppressed = true;
        let fs = vec![
            flag,
            finding("nesting_depth", Band::High, at(4)),
            finding("cyclomatic", Band::Warn, at(5)),
            ranked,
            muted,
        ];
        let findings = Findings::new(fs.clone(), Vec::new());
        let floor = deadhead_core::high_floor(&findings.active());
        for f in &fs {
            let errs = severity(f) == DiagnosticSeverity::ERROR;
            assert_eq!(errs, floor.iter().any(|g| g == f), "{f:?}");
        }
    }

    // A client compares a diagnostic by its message and range, so text that moves with the
    // corpus, a band-fired finding's percentile, or an order that moves with the scan, would
    // re-report unchanged findings in files nobody touched.
    #[test]
    fn a_file_publishes_in_one_order_with_no_corpus_rank_in_a_band_message() {
        let mut deep = finding("nesting_depth", Band::Warn, vec![Location::new(A, 2, "f")]);
        deep.percentile = Some(0.97);
        let empty = finding("empty_body", Band::High, vec![Location::new(A, 1, "")]);
        let mut first = diagnostics(vec![deep.clone(), empty.clone()], Shown::default());
        let mut second = diagnostics(vec![empty, deep], Shown::default());
        settle(&mut first);
        settle(&mut second);
        assert_eq!(first, second);
        let got = &first[Path::new(A)];
        assert_eq!(got[0].range.start.line, 0);
        assert_eq!(got[1].message, "f: nesting_depth 9 (warn)");
        assert_eq!(got[1].data, None);
    }

    // Claude Code reports a diagnostic as new when its message changes, so an edit that only
    // shifts lines must leave every message as it was; the lines travel in the range and in
    // related information.
    #[test]
    fn a_message_names_no_line_an_edit_above_it_would_move() {
        let read = |shift: usize| {
            let at = |file, line, unit| Location::new(file, line + shift, unit);
            let mut cohesion = finding(
                "low_cohesion",
                Band::Warn,
                vec![at(C, 1, "parsePort"), at(C, 9, "readJson")],
            );
            cohesion.value = Some(2);
            let mut clone = finding(
                "duplicate",
                Band::High,
                vec![at(A, 2, "f"), at(B, 7, "g"), at(B, 20, "h")],
            );
            clone.distance = Some(1);
            let package = finding(
                "incoherent_package",
                Band::High,
                vec![at(C, 3, "refresh"), at(B, 1, "load")],
            );
            let mut out: Vec<String> =
                diagnostics(vec![cohesion, clone, package], Shown::default())
                    .into_values()
                    .flatten()
                    .map(|d| d.message)
                    .collect();
            out.sort();
            out
        };
        let before = read(0);
        assert_eq!(before, read(5));
        assert!(before.iter().all(|m| !m.contains("line")), "{before:?}");
        assert!(
            before.contains(
                &"f: duplicated in 9 places (high), copies in the same directory; also at b.jl g; \
                  also at b.jl h"
                    .to_owned()
            ),
            "{before:?}"
        );
    }

    // Two sites of one finding with the same name in one file, overloads say, are told apart
    // by their lines, the only thing left that separates them.
    #[test]
    fn a_site_keeps_its_line_when_its_name_is_ambiguous_in_its_file() {
        let mut clone = finding(
            "duplicate",
            Band::High,
            vec![
                Location::new(A, 2, "f"),
                Location::new(B, 7, "g"),
                Location::new(B, 20, "g"),
                Location::new(B, 30, ""),
            ],
        );
        clone.distance = Some(1);
        let out = diagnostics(vec![clone], Shown::default());
        assert_eq!(
            out[Path::new(A)][0].message,
            "f: duplicated in 9 places (high), copies in the same directory; also at b.jl:7 g; \
             also at b.jl:20 g; \
             also at b.jl:30"
        );
    }

    #[test]
    fn a_long_site_list_is_cut_short_in_the_message() {
        let sites = (1..=9).map(|i| Location::new(B, i, "")).collect();
        let out = diagnostics(
            vec![finding("back_edge", Band::Warn, sites)],
            Shown::default(),
        );
        let message = &out[Path::new(B)][0].message;
        assert!(
            message.ends_with("also at line 6; and 3 more sites"),
            "{message}"
        );
    }

    #[test]
    fn a_skipped_script_sits_on_the_config_line_naming_it() {
        let config = Path::new("/w/.deadhead.toml");
        let text = "[bands]\n\n[scripts.todo]\npath = \".deadhead/todo.lua\"\n";
        let read = |p: &Path| (p == config).then(|| text.to_owned());
        let warnings = [
            AnalyzeWarning::SkippedScript(ScriptNote {
                rule: "todo".to_owned(),
                script: PathBuf::from("/w/.deadhead/todo.lua"),
                reason: "not trusted; run `deadhead trust /w` once you have read it".to_owned(),
                kind: ScriptNoteKind::Skipped,
            }),
            AnalyzeWarning::UnknownMetric(UnknownMetric {
                file: A.to_owned(),
                line: 2,
                token: "cyclomaticc".to_owned(),
            }),
        ];
        let mut out = FileDiagnostics::new();
        add_warnings(&warnings, config, &read, &mut out);
        let d = &out[config][0];
        assert_eq!(d.range.start.line, 3);
        assert_eq!(d.severity, Some(DiagnosticSeverity::WARNING));
        assert_eq!(
            d.message.matches("deadhead trust").count(),
            1,
            "{}",
            d.message
        );
        assert_eq!(out[Path::new(A)][0].range.start.line, 1);
    }

    #[test]
    fn an_empty_library_sits_on_the_config_line_naming_it() {
        let config = Path::new("/w/.deadhead.toml");
        let text = "[bands]\n\n[libraries.dep]\npath = \"vendor/dep\"\n";
        let read = |p: &Path| (p == config).then(|| text.to_owned());
        let warnings = [AnalyzeWarning::EmptyLibrary(EmptyLibrary {
            library: "dep".to_owned(),
            roots: vec![PathBuf::from("/w/vendor/dep")],
            scanned: 0,
        })];
        let mut out = FileDiagnostics::new();
        add_warnings(&warnings, config, &read, &mut out);
        let d = &out[config][0];
        assert_eq!(d.range.start.line, 2);
        assert!(d.message.contains("/w/vendor/dep"), "{}", d.message);
    }

    #[test]
    fn a_passed_over_config_is_flagged_on_its_own_first_line() {
        let ignored = PathBuf::from("/w/sub/.deadhead.toml");
        let read = |p: &Path| (p == ignored).then(|| "[rules]\n".to_owned());
        let warnings = [AnalyzeWarning::IgnoredConfig(IgnoredConfig {
            path: ignored.clone(),
            read: PathBuf::from("/w/.deadhead.toml"),
        })];
        let mut out = FileDiagnostics::new();
        add_warnings(&warnings, Path::new("/w/.deadhead.toml"), &read, &mut out);
        let d = &out[&ignored][0];
        assert_eq!(d.range.start.line, 0);
        assert!(d.message.contains("--config"), "{}", d.message);
    }

    #[test]
    fn a_line_past_the_text_ranges_over_its_start() {
        let r = line_range(Some("a\n"), 5);
        assert_eq!(r, Range::new(Position::new(4, 0), Position::new(4, 0)));
        assert_eq!(line_range(None, 0).start, Position::new(0, 0));
    }
}
