//! `deadhead check`: resolve the config, run the scan, and report it.

use anyhow::Result;
use deadhead_core::{
    Analysis, AnalyzeRequest, Findings, GrammarSource, Overrides, analyze, errors,
    github_annotations, high_floor, text_report,
};
use deadhead_grammars::Registry;

use crate::options::{CheckArgs, Format, ReportArgs};
use crate::scan::Scan;
use crate::stdout;
use crate::timings;

/// Runs a scan and prints its report. Returns whether the run passed: always, unless
/// `--check` found an error-severity finding.
///
/// `--check` gates on the high-band floor of the unsuppressed findings, the satisfiable
/// gate: the percentile-ranked report is never empty, so it is the triage output rather
/// than the gate. `--since` asks the ratchet's question, which needs the base revision
/// scored too, so it reads `errors` rather than filtering this scan's report.
pub fn run(args: &CheckArgs) -> Result<bool> {
    let scan = Scan::new(&args.paths, &args.config, args.trust_repo, args.no_cache)?;
    let registry = Registry::new();
    let request = AnalyzeRequest {
        base: args.base.clone(),
        overrides: Overrides {
            cut: args.cut,
            ..Overrides::default()
        },
        ..scan.request(args.threads)
    };
    if let Some(since) = &args.since {
        let gated = errors(&request, &registry, Some(since))?;
        scan.finish();
        warn(&gated, &registry);
        emit(&gated.findings, &args.report)?;
        return Ok(!args.check || gated.findings.is_empty());
    }
    let analysis = analyze(&request, &registry)?;
    scan.finish();
    warn(&analysis, &registry);
    if args.check {
        let gated = high_floor(&analysis.findings.active());
        emit(&gated, &args.report)?;
        return Ok(gated.is_empty());
    }
    // The JSON carries every finding, suppressed ones marked; the text report leaves them
    // out and counts them, and the annotations leave them out.
    emit(&analysis.findings, &args.report)?;
    Ok(true)
}

/// The scan's warnings on stderr: config and directive warnings one per line, and one
/// line per skipped extension with the reason and every file it left out.
pub fn warn(analysis: &Analysis, grammars: &Registry) {
    for w in &analysis.warnings {
        eprintln!("warning: {w}");
    }
    for (ext, paths) in analysis.skipped_by_extension() {
        let reason = grammars.unparseable_reason(paths[0]).unwrap_or_default();
        eprintln!("warning: skipping .{ext} files: {reason}");
        for path in paths {
            eprintln!("  {}", path.display());
        }
    }
}

/// Writes the findings as `report` asks, followed by a blank line for the two report
/// formats.
fn emit(findings: &Findings, report: &ReportArgs) -> Result<()> {
    let text = timings::phase("render", || -> Result<String> {
        Ok(match report.format {
            Format::Text => text_report(findings, report.all) + "\n",
            Format::Github => github_annotations(findings) + "\n",
            Format::Json => serde_json::to_string_pretty(findings)? + "\n",
        })
    })?;
    stdout::print(&text)?;
    Ok(())
}
