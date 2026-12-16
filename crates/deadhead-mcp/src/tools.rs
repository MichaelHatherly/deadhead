//! The three tools as functions over the analysis thread's [`Space`]: what each reads of the
//! engine and how it answers. A failure the agent can act on, such as an unknown path, is a
//! tool result marked as an error, which the agent reads; the protocol error rmcp would
//! otherwise send is rendered opaquely by most clients.

use std::fmt::Write as _;
use std::path::Path;

use deadhead_core::{
    Analysis, AnalyzeWarning, Band, BandPair, Finding, FindingKind, Findings, GrammarSource,
    closing_notes, plural, severity, site_rule_note, unaccepted_note, value_meaning,
};
use deadhead_engine::{Engine, Evidence, Explained, GraphArgs, Space, Unranked};
use deadhead_grammars::Registry;
use deadhead_lsp::{Limits, Shown, diagnostic_lines, flag_subject};
use rmcp::model::{CallToolResult, ContentBlock};

/// The most bytes of finding lines a `check` summary carries. The JSON block holds every
/// finding, so the cut only spares the agent's context, and says what it cut.
pub const SUMMARY_BYTES: usize = 8_000;

/// The most paths a `check` summary names. The agent sent the list and the JSON block
/// names every finding's file, so the summary only reminds it what it asked about.
const NAMED_PATHS: usize = 5;

pub fn tool_error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.into())])
}

/// A result an agent reads: `text` first, then `json` as a second text block when given.
/// Never `structuredContent`, which Claude Code hands the model in place of the text.
fn answer(text: String, json: Option<&impl serde::Serialize>) -> CallToolResult {
    let mut content = vec![ContentBlock::text(text)];
    if let Some(json) = json.and_then(|j| serde_json::to_string(j).ok()) {
        content.push(ContentBlock::text(json));
    }
    CallToolResult::success(content)
}

/// The findings under `paths`, since `base` when given. Unless `all`, only those an absolute
/// band fires and no directive accepts, what the language server publishes by default.
pub fn check(
    space: &mut Space<'_>,
    paths: &[String],
    base: Option<String>,
    all: bool,
) -> CallToolResult {
    let scopes = match space.scopes(paths) {
        Ok(s) => s,
        Err(e) => return tool_error(e),
    };
    space.engine.set_base(base.clone());
    let analysis = match space.refresh() {
        Ok(a) => a.clone(),
        Err(e) => {
            space.engine.set_base(None);
            return tool_error(format!("deadhead: {e}"));
        }
    };
    let findings = space.scoped(&analysis.findings, &scopes);
    let place = header(paths, base);
    let shown = if all {
        findings.clone()
    } else {
        findings.filtered(|f| f.band_fired() && !f.suppressed)
    }
    .most_severe_first();
    let reading = Reading {
        root: &space.root,
        engine: &space.engine,
        shown: Shown {
            percentile_only: all,
            suppressed: all,
        },
    };
    let mut text = summary(&shown, &place, &reading);
    for note in space
        .unread(paths)
        .unwrap_or_default()
        .into_iter()
        .flatten()
    {
        let _ = writeln!(text, "{note}");
    }
    left_out(&mut text, &findings, all);
    notes(&mut text, &analysis, space);
    answer(text, Some(&shown))
}

/// What the summary's header says the findings sit under: the paths, and the base they
/// changed since when given.
fn header(paths: &[String], base: Option<String>) -> String {
    let place = if paths == ["."] {
        "the root".to_owned()
    } else {
        named_paths(paths)
    };
    let since = base.map_or_default(|b| format!(" changed since {b}"));
    format!("{place}{since}")
}

/// `paths` joined for the summary's header, past [`NAMED_PATHS`] cut to the first few and
/// a count of the rest.
fn named_paths(paths: &[String]) -> String {
    if paths.len() <= NAMED_PATHS {
        return paths.join(", ");
    }
    let rest = paths.len() - NAMED_PATHS;
    format!("{} and {rest} more paths", paths[..NAMED_PATHS].join(", "))
}

/// How a result renders findings as the hooks and the language server do: paths under
/// `root`, limits from the config `engine` scanned under in each file's language and
/// dialect, and the findings `shown` admits.
struct Reading<'a> {
    root: &'a Path,
    engine: &'a Engine<'a, Registry>,
    shown: Shown,
}

impl Reading<'_> {
    /// One line per diagnostic of `findings`, each followed by the identifier `explain`
    /// takes. The findings name their files relative to the root, as the JSON does; the
    /// formatter reads each file for its columns, so they are rooted again first.
    fn lines(&self, findings: &[Finding]) -> Vec<String> {
        let rooted = findings
            .iter()
            .map(|f| {
                let mut f = f.clone();
                for l in &mut f.locations {
                    l.file = self.root.join(&l.file).display().to_string();
                }
                f
            })
            .collect();
        let rooted = Findings::new(rooted, Vec::new());
        let config = self.engine.config().cloned().unwrap_or_default();
        let limits = Limits {
            config: &config,
            files: self.engine,
        };
        diagnostic_lines(&rooted, self.root, limits, self.shown)
            .into_iter()
            .map(|l| format!("{}  explain: {}\n", l.text, l.id))
            .collect()
    }
}

/// The findings an agent reads first: a count by band, then one line per diagnostic most
/// severe first until [`SUMMARY_BYTES`] is spent, how many were left out, and how many of
/// the findings listed a directive accepts. The count by band leaves those out, so the
/// closing line counts them; they are among the lines, never on top of them.
fn summary(findings: &Findings, place: &str, reading: &Reading<'_>) -> String {
    let active = findings.iter().filter(|f| !f.suppressed).count();
    let suppressed = findings.len() - active;
    let mut out = String::new();
    if active == 0 {
        let unsuppressed = if suppressed > 0 { "unsuppressed " } else { "" };
        let _ = writeln!(out, "No {unsuppressed}findings under {place}.");
    } else {
        let count = |band| {
            findings
                .iter()
                .filter(|f| !f.suppressed && f.absolute == band)
                .count()
        };
        let _ = writeln!(
            out,
            "{} under {place}: {} high, {} warn, {} by percentile alone. One line per site, \
             most severe first, each ending in the path:line:metric `explain` takes. The \
             findings JSON follows in a second block.",
            plural(active, "finding"),
            count(Band::High),
            count(Band::Warn),
            count(Band::Ok),
        );
    }
    budgeted(&mut out, &reading.lines(findings.items()));
    if suppressed > 0 {
        let (count, directives) = if suppressed == 1 {
            ("1 finding".to_owned(), "a deadhead-ignore directive")
        } else {
            (
                format!("{suppressed} findings"),
                "deadhead-ignore directives",
            )
        };
        let _ = writeln!(
            out,
            "Also listed: {count} accepted by {directives}, as hint lines, marked suppressed \
             in the JSON."
        );
    }
    out + &closing_notes(findings)
}

/// `lines` in order until [`SUMMARY_BYTES`] is spent, the first always, then how many were
/// left out.
fn budgeted(out: &mut String, lines: &[String]) {
    let mut spent = 0;
    let mut shown = 0;
    for line in lines {
        if shown > 0 && spent + line.len() > SUMMARY_BYTES {
            break;
        }
        spent += line.len();
        shown += 1;
        out.push_str(line);
    }
    if shown < lines.len() {
        let _ = writeln!(
            out,
            "{} more lines not shown; the JSON block lists every finding.",
            lines.len() - shown,
        );
    }
}

/// Unless `all`, a line counting the findings the default filter left out of `findings`,
/// and how to ask for them.
fn left_out(out: &mut String, findings: &Findings, all: bool) {
    if all {
        return;
    }
    let ranked = findings
        .iter()
        .filter(|f| !f.band_fired() && !f.suppressed)
        .count();
    let accepted = findings.iter().filter(|f| f.suppressed).count();
    if ranked + accepted > 0 {
        let _ = writeln!(
            out,
            "Left out: {} ranked by percentile alone, {} accepted by deadhead-ignore \
             directives. Pass `all: true` to see them.",
            plural(ranked, "finding"),
            accepted
        );
    }
}

/// The scan's warnings as `deadhead check` prints them: the trust store that could not be
/// read, config, directive and library warnings, a config file the cascade passed over,
/// and one line per extension no grammar parses. The
/// script warnings are left to the notes the summary already closes with.
fn notes(out: &mut String, analysis: &Analysis, space: &Space<'_>) {
    if let Some(e) = &space.trust_error {
        let _ = writeln!(out, "warning: no repository script runs: {e}");
    }
    for w in &analysis.warnings {
        if matches!(
            w,
            AnalyzeWarning::Config(_)
                | AnalyzeWarning::UnknownMetric(_)
                | AnalyzeWarning::EmptyLibrary(_)
                | AnalyzeWarning::IgnoredConfig(_)
        ) {
            let _ = writeln!(out, "warning: {w}");
        }
    }
    for (ext, paths) in analysis.skipped_by_extension() {
        let reason = space
            .registry
            .unparseable_reason(paths[0])
            .unwrap_or_default();
        let files = plural(paths.len(), "file");
        let _ = writeln!(out, "warning: skipping {files} with .{ext}: {reason}");
    }
}

pub fn explain(space: &mut Space<'_>, id: &str) -> CallToolResult {
    if !space.analysed()
        && let Err(e) = space.refresh()
    {
        return tool_error(format!("deadhead: {e}"));
    }
    let explained = match space.explain(id) {
        Ok(explained) => explained,
        Err(e) => return tool_error(e),
    };
    let reading = Reading {
        root: &space.root,
        engine: &space.engine,
        shown: Shown {
            percentile_only: true,
            suppressed: true,
        },
    };
    let mut text = String::new();
    for f in &explained.findings {
        explanation(&mut text, f, &explained, &reading);
    }
    let what = explained
        .description
        .clone()
        .unwrap_or_else(|| "no description is declared for it.".to_owned());
    let _ = writeln!(text, "What {} measures: {what}", explained.metric);
    let _ = writeln!(text, "limits: {}", limits(&explained));
    let _ = writeln!(
        text,
        "accept it with a directive a reviewer will see, such as `{}` on its line or the line \
         above",
        explained.directive
    );
    if explained.findings.iter().any(|f| f.locations.len() > 1) {
        let _ = writeln!(text, "{}", site_rule_note(&explained.metric));
    }
    answer(text, Some(&explained))
}

/// The metric's band as the resolved config sets it, or why it has none.
fn limits(explained: &Explained) -> String {
    let flag = explained
        .findings
        .iter()
        .any(|f| f.kind == FindingKind::Flag);
    match explained.limits {
        Some((warn, high)) => {
            format!(
                "warn from {warn}, high from {high}, both inclusive, as the project's resolved \
                 config sets them"
            )
        }
        None if flag => "none, the metric is a flag: its presence is the finding".to_owned(),
        None => "none declared for it".to_owned(),
    }
}

/// One finding of `explained` read out: its lines as `check` gives them, value and where it
/// sits against the metric's band, band, percentile or why it has none, suppression, and
/// every site with the evidence its label carries.
fn explanation(out: &mut String, f: &Finding, explained: &Explained, reading: &Reading<'_>) {
    for line in reading.lines(std::slice::from_ref(f)) {
        out.push_str(&line);
    }
    let value = match f.value {
        Some(v) => v.to_string(),
        None => "none; the finding is a flag, so its presence is the finding".to_owned(),
    };
    let _ = writeln!(out, "value: {value}");
    if let Some(meaning) = meaning(f, explained) {
        let _ = writeln!(out, "meaning: {meaning}");
    }
    let _ = writeln!(
        out,
        "band: {}\npercentile: {}",
        band_text(f.absolute),
        percentile_text(f, explained)
    );
    if f.suppressed {
        let _ = writeln!(out, "suppressed: yes, by a deadhead-ignore directive");
    } else if let Some(missing) = unaccepted_note(f, str::to_owned) {
        let _ = writeln!(out, "suppressed: no, {missing}");
    }
    list_sites(out, f);
    let ours = |e: &&Evidence| {
        let mut sites = f.locations.iter();
        sites.any(|l| l.line == e.line && l.unit == e.unit)
    };
    if let Some(e) = explained.evidence.iter().find(ours) {
        line_evidence(out, e);
    }
    out.push('\n');
}

/// What a finding's value says: where it sits against the metric's band, else the reading
/// the metric's description gives a value.
fn meaning(f: &Finding, explained: &Explained) -> Option<String> {
    let reading = f.value.and_then(|v| usize::try_from(v).ok());
    if let (Some(v), Some(limits)) = (reading, explained.limits) {
        return Some(against(v, limits, f.absolute));
    }
    let clause = value_meaning(explained.description.as_deref()?)?;
    Some(format!("{} {clause}", f.value?))
}

/// What a band means for the finding reported in it.
fn band_text(band: Band) -> &'static str {
    match band {
        Band::High => {
            "high: past the metric's high threshold, or a flag, so it is in the error floor \
             `deadhead check --check` gates on"
        }
        Band::Warn => "warn: past the metric's warn threshold",
        Band::Ok => {
            "ok: within the absolute band, reported because its percentile reaches the \
             corpus cut"
        }
    }
}

/// A finding's percentile and what it reads as, or why it has none.
fn percentile_text(f: &Finding, explained: &Explained) -> String {
    match f.percentile {
        Some(p) => format!(
            "{p:.2} (p{}), the fraction of this codebase's {} readings in the same language \
             at or below this one, so 1 is the highest reading",
            (p * 100.0).round_ties_even(),
            f.metric
        ),
        None if f.kind == FindingKind::Flag => "none: a flag carries no rank".to_owned(),
        None => format!(
            "none: {}",
            explained
                .unranked
                .as_ref()
                .map_or_else(String::new, |u| unranked(u, &f.metric))
        ),
    }
}

/// Every site of a finding, with its unit and the evidence its label carries.
fn list_sites(out: &mut String, f: &Finding) {
    let _ = writeln!(out, "sites:");
    for l in &f.locations {
        let unit = if l.unit.is_empty() {
            String::new()
        } else {
            format!("  {}", l.unit)
        };
        let label = if l.label.is_empty() {
            String::new()
        } else if f.kind == FindingKind::Flag {
            format!("  evidence: {}", flag_subject(&f.metric, &l.label))
        } else {
            format!("  evidence: {}", l.label)
        };
        let _ = writeln!(out, "  {}:{}{unit}{label}", l.file, l.line);
    }
}

/// Where inside its unit a reading comes from: the deepest nesting, or the lines that cost
/// most cognitive complexity, five at most.
fn line_evidence(out: &mut String, e: &Evidence) {
    if let Some(d) = e.deepest {
        let _ = writeln!(out, "deepest nesting at line {}, depth {}", d.line, d.depth);
    }
    if !e.costliest.is_empty() {
        let lines: Vec<String> = e
            .costliest
            .iter()
            .take(5)
            .map(|c| format!("{} (+{})", c.line, c.cost))
            .collect();
        let _ = writeln!(out, "costliest lines: {}", lines.join(", "));
    }
}

/// Why a `metric` reading has no percentile, and what it is judged on instead.
fn unranked(why: &Unranked, metric: &str) -> String {
    match why {
        Unranked::Tied {
            language,
            readings,
            low,
            cut,
        } => format!(
            "{low} of the {readings} {} readings are 0 or 1, so a reading of 1 already ranks \
             at p{}, at or above the cut of p{}. A rank would fire on every reading of 1, so \
             the scan withholds it and reads {metric} on its band alone",
            in_language(language.as_deref(), metric),
            (sample_f64(*low) / sample_f64(*readings) * 100.0).round_ties_even(),
            (cut * 100.0).round_ties_even()
        ),
        Unranked::Crowded {
            language,
            readings,
            firing,
            cut,
        } => {
            let meant = (cut * sample_f64(*readings)).round_ties_even();
            format!(
                "{firing} of the {readings} {} readings rank at or above the cut of p{}, so \
                 the cut leaves out {} where it is set to leave out {meant}. A rank would name \
                 a crowd rather than outliers, so the scan withholds it and reads {metric} on \
                 its band alone",
                in_language(language.as_deref(), metric),
                (cut * 100.0).round_ties_even(),
                readings - firing
            )
        }
        Unranked::Thin {
            language,
            readings,
            floor,
        } => format!(
            "this codebase has only {readings} {language} {metric} readings, under the {floor} \
             a rank needs, so the scan reads {metric} on its band alone"
        ),
        Unranked::Floor { floor, counting } => format!(
            "the {metric} pass ranks a reading once it has scored {floor} {counting}, and this \
             codebase gave it fewer, so it reads {metric} on its band alone"
        ),
        Unranked::Never => format!("{metric} carries no rank and is read on its band alone"),
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "sample counts stay far below 2^52"
)]
fn sample_f64(count: usize) -> f64 {
    count as f64
}

/// `metric` qualified by `language`, or bare for a corpus pass, which reads every language.
fn in_language(language: Option<&str>, metric: &str) -> String {
    language.map_or_else(|| metric.to_owned(), |l| format!("{l} {metric}"))
}

/// Where `value` sits against the `(warn, high)` limits, or why the band reported differs
/// from the one the limits give.
fn against(value: usize, (warn, high): BandPair, reported: Band) -> String {
    let reached = severity(value, (warn, high));
    if reached != reported {
        return format!(
            "{value} reaches the {} band, but the rule reports it at {}",
            reached.name(),
            reported.name()
        );
    }
    match reached {
        Band::High if value == high => format!("{value} reaches the high limit of {high}"),
        Band::High => format!("{value} is {} past the high limit of {high}", value - high),
        Band::Warn if value == warn => format!(
            "{value} reaches the warn limit of {warn} and is {} short of the high one",
            high - value
        ),
        Band::Warn => format!(
            "{value} is {} past the warn limit of {warn} and {} short of the high one",
            value - warn,
            high - value
        ),
        Band::Ok => format!(
            "{value} is {} short of the warn limit of {warn}",
            warn - value
        ),
    }
}

/// The graph `args` names, drawn over the paths the scan read. A path it never read is not
/// drawn, as `check` reports nothing in it, and a note after the diagram says why; when no
/// path was read the notes are the whole answer.
pub fn graph(space: &mut Space<'_>, mut args: GraphArgs) -> CallToolResult {
    if let Err(e) = space.refresh() {
        return tool_error(format!("deadhead: {e}"));
    }
    let mut notes = Vec::new();
    if let Some(paths) = args.paths.take() {
        let read = match split_unread(space, paths, &mut notes) {
            Ok(read) => read,
            Err(e) => return tool_error(e),
        };
        if read.is_empty() {
            return answer(notes.join("\n"), None::<&()>);
        }
        args.paths = Some(read);
    }
    match space.graph(args) {
        Ok(text) => {
            let mut content = vec![ContentBlock::text(text)];
            if !notes.is_empty() {
                content.push(ContentBlock::text(notes.join("\n")));
            }
            CallToolResult::success(content)
        }
        Err(e) => tool_error(e),
    }
}

/// The paths of `paths` the scan read, with a note added to `notes` for each it never read.
fn split_unread(
    space: &Space<'_>,
    paths: Vec<String>,
    notes: &mut Vec<String>,
) -> Result<Vec<String>, String> {
    let unread = space.unread(&paths)?;
    let mut read = Vec::new();
    for (path, note) in paths.into_iter().zip(unread) {
        match note {
            Some(note) => notes.push(note),
            None => read.push(path),
        }
    }
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A value equal to a limit reached it: the bands are inclusive, so the meaning never
    // reads as zero past one.
    #[test]
    fn a_value_at_a_limit_reaches_it() {
        assert_eq!(
            against(4, (4, 6), Band::Warn),
            "4 reaches the warn limit of 4 and is 2 short of the high one"
        );
        assert_eq!(
            against(6, (4, 6), Band::High),
            "6 reaches the high limit of 6"
        );
        assert_eq!(
            against(5, (4, 6), Band::Warn),
            "5 is 1 past the warn limit of 4 and 1 short of the high one"
        );
        assert_eq!(
            against(2, (4, 6), Band::Ok),
            "2 is 2 short of the warn limit of 4"
        );
    }
}
