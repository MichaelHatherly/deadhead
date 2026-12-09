//! Findings as people and CI read them: the plain-text report and GitHub Actions workflow
//! commands. Programs read the JSON form `Findings` serialises to instead.

use std::fmt::Write;
use std::path::PathBuf;

use crate::report::{Band, Finding, Findings, Location};

/// The score column every renderer shares: the absolute band, plus the corpus percentile
/// rounded to a whole percent, half to even, when one ranks the value.
pub fn score_suffix(f: &Finding) -> String {
    let band = f.absolute.name();
    match f.percentile {
        None => format!("({band})"),
        Some(p) => format!("({band}; p{})", (p * 100.0).round_ties_even()),
    }
}

/// `n` and `noun`, the noun given a plural `s` unless `n` is one.
pub fn plural(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// A location's label as it renders, set off from the unit name so the two read apart.
/// Empty for a site whose finding attached no meaning to it.
// deadhead-ignore: duplicate -- optional-column formatters; each column has its own framing
fn note(loc: &Location) -> String {
    if loc.label.is_empty() {
        String::new()
    } else {
        format!("  [{}]", loc.label)
    }
}

/// A location's unit as its own column, or nothing when the site has no name.
// deadhead-ignore: duplicate -- optional-column formatters; each column has its own framing
fn unit_column(loc: &Location) -> String {
    if loc.unit.is_empty() {
        String::new()
    } else {
        format!("  {}", loc.unit)
    }
}

fn value_text(f: &Finding) -> String {
    f.value.map_or_else(String::new, |v| format!(" {v}"))
}

/// A clone cluster's module-graph spread as the boundary its copies sit across, empty for
/// every other finding.
// deadhead-ignore: duplicate -- same distance buckets, worded for the CLI here and the editor in deadhead-lsp
fn spread_text(f: &Finding) -> &'static str {
    match f.distance {
        None => "",
        Some(0) => " within one file",
        Some(1) => " within one directory",
        Some(2) => " within one community",
        Some(_) => " across communities",
    }
}

/// The text report: each finding as `file:line  unit  metric value (scores)`, a clone
/// cluster's spread after its scores, an `also at` line per extra location, then the counts
/// of findings left out, so neither kind reads as clean code, and the pattern rules that
/// matched nothing. A finding its percentile alone fired is left out and counted unless
/// `percentile_only`; one a directive suppressed is always left out and counted.
pub fn text_report(findings: &Findings, percentile_only: bool) -> String {
    let mut out = String::new();
    let mut suppressed = 0;
    let mut hidden = 0;
    let mut shown = 0;
    for f in findings {
        if f.suppressed {
            suppressed += 1;
            continue;
        }
        if !percentile_only && !f.band_fired() {
            hidden += 1;
            continue;
        }
        let Some(anchor) = f.anchor() else { continue };
        let _ = writeln!(
            out,
            "{}:{}{}{}  {}{} {}{}",
            anchor.file,
            anchor.line,
            unit_column(anchor),
            note(anchor),
            f.metric,
            value_text(f),
            score_suffix(f),
            spread_text(f)
        );
        also_at(&mut out, f);
        shown += 1;
    }
    if shown == 0 && suppressed == 0 && hidden == 0 {
        out.push_str("No findings.\n");
    }
    if hidden > 0 {
        let _ = writeln!(
            out,
            "{hidden} finding(s) ranked by percentile alone hidden; --all shows them"
        );
    }
    if suppressed > 0 {
        let _ = writeln!(out, "{suppressed} finding(s) suppressed by directives");
    }
    out + &closing_notes(findings)
}

/// The notes closing the text report: the pattern rules that matched nothing, the scripted
/// rules that did not run, those that ran only under a run-wide opt-in, and the files the
/// walk left out. Each would otherwise read as clean or reviewed code.
pub fn closing_notes(findings: &Findings) -> String {
    let mut out = String::new();
    if let Some(unmatched) = unmatched_note(findings) {
        let _ = writeln!(out, "warning: {unmatched}");
    }
    let skipped = findings.skipped_scripts().iter();
    list_scripts(
        &mut out,
        "warning: script rule(s) skipped, so they reported nothing:",
        skipped.map(|s| (&s.rule, &s.script, &s.reason)),
    );
    let opted_in = findings.opted_in_scripts().iter();
    list_scripts(
        &mut out,
        "note: script rule(s) ran without recorded trust, under a run-wide opt-in:",
        opted_in.map(|s| (&s.rule, &s.script, &s.reason)),
    );
    let files = findings.skipped_files();
    if !files.is_empty() {
        let _ = writeln!(
            out,
            "note: {} file(s) skipped as generated, vendored or too large; `scan_generated`, \
             `scan_vendored` and `max_file_bytes` in .deadhead.toml read them:",
            files.len()
        );
        for file in files {
            let _ = writeln!(out, "  {}: {}", file.path.display(), file.reason);
        }
    }
    let unjudged = findings.unjudged_parameters();
    if !unjudged.is_empty() {
        let _ = writeln!(
            out,
            "note: {} parameter list(s) hold a parse error, so `unused_parameter` did not \
             judge their parameters:",
            unjudged.len()
        );
        for l in unjudged {
            let _ = writeln!(out, "  {}:{}  {}", l.file, l.line, l.unit);
        }
    }
    out
}

/// The pattern rules that matched nothing anywhere, or `None` when every one matched.
fn unmatched_note(findings: &Findings) -> Option<String> {
    let unmatched = findings.unmatched();
    (!unmatched.is_empty())
        .then(|| format!("pattern rule(s) matched nothing: {}", unmatched.join(", ")))
}

/// `header` and a line per script rule `(rule, script, reason)`, or nothing for none.
fn list_scripts<'a>(
    out: &mut String,
    header: &str,
    scripts: impl Iterator<Item = (&'a String, &'a PathBuf, &'a String)>,
) {
    let mut scripts = scripts.peekable();
    if scripts.peek().is_none() {
        return;
    }
    let _ = writeln!(out, "{header}");
    for (rule, script, reason) in scripts {
        let _ = writeln!(out, "  `{rule}` ({}): {reason}", script.display());
    }
}

/// An `also at` line per location after the anchor, then the sites a partly accepted
/// finding still lacks a directive at.
fn also_at(out: &mut String, f: &Finding) {
    for extra in &f.locations[1..] {
        let _ = writeln!(
            out,
            "    also at {}:{}{}{}",
            extra.file,
            extra.line,
            unit_column(extra),
            note(extra)
        );
    }
    if let Some(missing) = unaccepted_note(f, str::to_owned) {
        let _ = writeln!(out, "    {missing}");
    }
}

/// For a finding a directive accepts at some sites but not all, of a metric needing one at
/// every site, the clause naming the sites still without one, each path written by `path`.
pub fn unaccepted_note(f: &Finding, path: impl Fn(&str) -> String) -> Option<String> {
    let accepted = f.locations.iter().filter(|l| l.accepted).count();
    if accepted == 0 {
        return None;
    }
    let missing: Vec<String> = f
        .locations
        .iter()
        .filter(|l| !l.accepted)
        .map(|l| format!("{}:{}", path(&l.file), l.line))
        .collect();
    let sites = match missing.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => return None,
    };
    Some(format!(
        "accepted at {accepted} of {} sites: add `deadhead-ignore: {}` at {sites} to accept it",
        f.locations.len(),
        f.metric
    ))
}

/// Workflow commands escape `%`, `\r` and `\n` in a message so none breaks the line.
fn escape_data(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// A property value additionally escapes the `:` and `,` that delimit properties.
fn escape_prop(s: &str) -> String {
    escape_data(s).replace(':', "%3A").replace(',', "%2C")
}

/// A finding read at one of its sites, `unit: metric value (scores)  [label]`.
fn site_reading(f: &Finding, at: &Location) -> String {
    let prefix = if at.unit.is_empty() {
        String::new()
    } else {
        format!("{}: ", at.unit)
    };
    format!(
        "{prefix}{}{} {}{}",
        f.metric,
        value_text(f),
        score_suffix(f),
        note(at)
    )
}

/// One finding's single-line message, `unit: metric value (scores)`, with `; also at
/// file:line` per extra location, since an annotation anchors at one line only.
fn annotation_message(f: &Finding, anchor: &Location) -> String {
    let mut msg = site_reading(f, anchor);
    for extra in &f.locations[1..] {
        let _ = write!(
            msg,
            "; also at {}:{}{}",
            extra.file,
            extra.line,
            note(extra)
        );
    }
    if let Some(missing) = unaccepted_note(f, str::to_owned) {
        let _ = write!(msg, "; {missing}");
    }
    msg
}

/// The findings as GitHub Actions workflow commands, one `::error` or `::warning` line per
/// unsuppressed finding, anchored at its first location. A high-band finding is an error,
/// any other a warning. GitHub shows each as a check annotation, inline on the diff when
/// the anchored line is part of the change. A pattern rule that matched nothing and a
/// scripted rule that did not run are each a warning with no anchor, and a file the walk
/// left out a notice anchored at the file.
pub fn github_annotations(findings: &Findings) -> String {
    let mut out = String::new();
    for f in findings.iter().filter(|f| !f.suppressed) {
        let Some(anchor) = f.anchor() else { continue };
        let level = if f.absolute == Band::High {
            "error"
        } else {
            "warning"
        };
        let _ = writeln!(
            out,
            "::{level} file={},line={},title={}::{}",
            escape_prop(&anchor.file),
            anchor.line,
            escape_prop(&format!("deadhead: {}", f.metric)),
            escape_data(&annotation_message(f, anchor))
        );
    }
    unanchored_notes(&mut out, findings);
    out
}

/// The workflow commands closing the annotations: a warning per pattern rule that matched
/// nothing and per skipped script, and a notice per script run unreviewed and per file the
/// walk left out.
fn unanchored_notes(out: &mut String, findings: &Findings) {
    if let Some(unmatched) = unmatched_note(findings) {
        let _ = writeln!(
            out,
            "::warning title={}::{}",
            escape_prop("deadhead: unmatched pattern rule"),
            escape_data(&unmatched)
        );
    }
    for s in findings.skipped_scripts() {
        let _ = writeln!(
            out,
            "::warning title={}::{}",
            escape_prop("deadhead: skipped script"),
            escape_data(&s.to_string())
        );
    }
    for s in findings.opted_in_scripts() {
        let _ = writeln!(
            out,
            "::notice title={}::{}",
            escape_prop("deadhead: untrusted script"),
            escape_data(&s.to_string())
        );
    }
    for f in findings.skipped_files() {
        let _ = writeln!(
            out,
            "::notice file={},title={}::{}",
            escape_prop(&f.path.to_string_lossy()),
            escape_prop("deadhead: skipped file"),
            escape_data(&f.reason.to_string())
        );
    }
    for l in findings.unjudged_parameters() {
        let _ = writeln!(
            out,
            "::notice file={},line={},title={}::{}",
            escape_prop(&l.file),
            l.line,
            escape_prop("deadhead: unjudged parameters"),
            escape_data(
                "this parameter list holds a parse error, so unused_parameter did not judge it"
            )
        );
    }
}
