//! `deadhead hook`: a coding agent's hook events, read as JSON on stdin and answered on stdout
//! in the shape the agent reads. Findings read as the language server publishes them, so an
//! agent sees the same text through either channel.
//!
//! Claude Code delivers a language server's diagnostics one tool call late and offers no way
//! to ask for a file's current ones, so its plugin reports through these hooks instead: after
//! each edit, the edited file's findings; before the agent finishes, the error findings the
//! working tree adds.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use deadhead_core::{
    Analysis, AnalyzeWarning, Finding, Findings, GrammarSource, Profiles, Repository, analyze,
    directive_example, errors, plural, relative_slashed, resolve_profiles, site_rule_note,
    unaccepted_note,
};
use deadhead_git::GitRepository;
use deadhead_grammars::Registry;
use deadhead_lsp::{DiagnosticLine, Limits, Shown, diagnostic_lines};
use serde_json::{Value, json};

use crate::hook_state::{Reader, Reported, Session};
use crate::options::{ClaudeCodeEvent, ConfigArgs, HookAgent};
use crate::scan::Scan;
use crate::stdout;

/// The revision the stop hook ratchets against.
const RATCHET_BASE: &str = "HEAD";

/// How many characters of finding lines a reply carries. Claude Code caps hook context at
/// 10,000 characters, and this leaves room for the lines around the list.
const LINES_BUDGET: usize = 9_000;

pub fn run(agent: &HookAgent) -> Result<bool> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let event: Value = serde_json::from_str(&input).context("the hook input is not JSON")?;
    let reply = match agent {
        HookAgent::ClaudeCode { event: kind } => match kind {
            ClaudeCodeEvent::PostToolUse => post_tool_use(&event)?,
            ClaudeCodeEvent::Stop => stop(&event)?,
        },
    };
    if let Some(reply) = reply {
        stdout::print(&format!("{reply}\n"))?;
    }
    Ok(true)
}

/// The edited file's findings as context for the agent, or a line saying it has none, so a
/// fix is confirmed as plainly as a finding is reported. Those the hook had not reported on
/// the file before in this session lead, marked new. Then what the edit cleared since
/// the hook last reported on the file in this session, how many findings directives
/// accept, and any directive naming no metric. Nothing for an event naming no file, a file
/// that no longer exists, or one no language claims.
fn post_tool_use(event: &Value) -> Result<Option<Value>> {
    let Some((file, root)) = edited_file(event) else {
        return Ok(None);
    };
    let scan = project_scan(&root)?;
    let registry = Registry::new();
    let profiles = resolve_profiles(&scan.config, &registry)?;
    if profiles.for_path(&file).is_none() {
        return Ok(None);
    }
    let analysis = analyze(&scan.request(None), &registry)?;
    scan.finish();
    let session = Session::open("claude-code", event["session_id"].as_str());
    let rel = relative_slashed(&file, &root);
    let edit = Edit {
        file: &file,
        before: session.load(&rel),
        rel,
        session: &session,
    };
    let limits = Limits {
        config: &scan.config,
        files: &profiles,
    };
    let mut reader = Reader::new(&root, limits);
    let mut text = edit_findings(&analysis, &edit, &mut reader);
    changes(&analysis, &edit, reader, &mut text);
    skipped_scripts(&analysis, &mut text);
    Ok(Some(json!({
        "hookSpecificOutput": {
            "hookEventName": "PostToolUse",
            "additionalContext": text,
        }
    })))
}

/// An edited file, its path relative to the project root, and what `session` last reported
/// on it, `None` when it has reported nothing on it.
struct Edit<'a> {
    file: &'a Path,
    rel: String,
    session: &'a Session,
    before: Option<Vec<Reported>>,
}

/// The lines of the findings with a site in the edited file, those new since the last report
/// leading, then the lines of those findings in other files that share a site with it.
fn edit_findings(analysis: &Analysis, edit: &Edit<'_>, reader: &mut Reader<'_>) -> String {
    let root = reader.root();
    let limits = reader.limits();
    let (fresh, known) = split_new(analysis, edit.file, edit.before.as_deref(), reader);
    let lines_of = |findings: Vec<Finding>| -> (Vec<DiagnosticLine>, Vec<DiagnosticLine>) {
        diagnostic_lines(
            &Findings::new(findings, Vec::new()),
            root,
            limits,
            Shown::default(),
        )
        .into_iter()
        .partition(|l| l.file == edit.file)
    };
    let (fresh_own, fresh_shared) = lines_of(fresh);
    let (known_own, known_shared) = lines_of(known);
    let added = fresh_own.len();
    let lines = marked(fresh_own, known_own);
    let shown = &edit.rel;
    let mut text = if lines.is_empty() {
        format!("deadhead: no findings in {shown} after this edit.")
    } else {
        format!(
            "deadhead: {} in {shown} after this edit{}:\n{}",
            plural(lines.len(), "finding"),
            since(edit.before.is_some(), added, edit.session),
            listed(&lines, &format!("deadhead check {shown}"), LINES_BUDGET)
        )
    };
    let shared = marked(fresh_shared, known_shared);
    if !shared.is_empty() {
        let budget = LINES_BUDGET.saturating_sub(text.len());
        let _ = write!(
            text,
            "\ndeadhead: findings in other files that share a site with {shown}:\n{}",
            listed(&shared, "deadhead check .", budget)
        );
    }
    text
}

/// The file a tool event edited, canonical, and the project root it is scanned under, or
/// `None` for an event naming no file or a file that no longer exists.
fn edited_file(event: &Value) -> Option<(PathBuf, PathBuf)> {
    let named = event["tool_input"]["file_path"].as_str()?;
    let cwd = event["cwd"].as_str().map(PathBuf::from);
    let file = match &cwd {
        Some(cwd) => cwd.join(named),
        None => PathBuf::from(named),
    };
    let file = dunce::canonicalize(file).ok()?;
    let root = project_root(&file, cwd.as_deref());
    Some((file, root))
}

/// A scan of the project at `root` under its discovered config, as the hooks run it.
fn project_scan(root: &Path) -> Result<Scan> {
    Scan::new(&[root.to_owned()], &ConfigArgs::default(), false, false)
}

/// How the findings on an edited file compare with the last report on it this session:
/// `added` of them new, or none marked new on the first report a session keeps.
fn since(reported_before: bool, added: usize, session: &Session) -> String {
    match (reported_before, added) {
        (false, _) if session.keeps() => {
            " (the first report on it this session, so none is marked new)".to_owned()
        }
        (false, _) => String::new(),
        (true, 0) => ", none new".to_owned(),
        (true, n) => format!(", {n} new"),
    }
}

/// The findings with a site in `file`, split into those the hook did not report on it
/// `before`, unsuppressed, and those it did. With nothing reported before there is nothing
/// to compare with, so none is new.
fn split_new(
    analysis: &Analysis,
    file: &Path,
    before: Option<&[Reported]>,
    reader: &mut Reader<'_>,
) -> (Vec<Finding>, Vec<Finding>) {
    let mut fresh = Vec::new();
    let mut known = Vec::new();
    for f in analysis.findings.iter().filter(|f| touches(f, file)) {
        let key = reader.key(f);
        let seen = |b: &[Reported]| b.iter().any(|r| !r.suppressed && r.key == key);
        if before.is_some_and(|b| !seen(b)) {
            fresh.push(f.clone());
        } else {
            known.push(f.clone());
        }
    }
    (fresh, known)
}

/// The lines of new findings first, each marked `new: `, then the rest, so the list is cut
/// short, if at all, among findings the agent has already read.
fn marked(fresh: Vec<DiagnosticLine>, known: Vec<DiagnosticLine>) -> Vec<String> {
    let fresh = fresh.into_iter().map(|l| format!("new: {}", l.text));
    fresh.chain(texts(known)).collect()
}

/// Whether `f` has a site in `file`.
fn touches(f: &Finding, file: &Path) -> bool {
    f.locations.iter().any(|l| Path::new(&l.file) == file)
}

/// Appends to `text` what the edit cleared on the edited file since its session last
/// reported on it, keyed as the ratchet keys findings, then the findings a directive accepts,
/// named the first time and counted after, then a warning per directive in the file naming
/// no metric. Each cleared finding takes a line, read as its message was. A finding the file
/// shared with another, a duplicate's other copy, also clears on that file, read as it was
/// reported there, in a line naming the file. Records what was reported, on the edited file
/// and on each file sharing a finding with it, for the next edit.
fn changes(analysis: &Analysis, edit: &Edit<'_>, mut reader: Reader<'_>, text: &mut String) {
    let before = edit.before.as_deref().unwrap_or_default();
    let rel = &edit.rel;
    let (now, accepted) = reported_on(analysis, edit.file, &mut reader);
    let partners = partner_states(before, &now, edit);
    let gone = |r: &&Reported| {
        !r.suppressed
            && !now.iter().any(|(_, n)| n.key == r.key)
            && !accepted.iter().any(|a| a.key == r.key)
    };
    for r in before.iter().filter(gone) {
        let _ = write!(text, "\ndeadhead: cleared: {}", r.name);
    }
    for (partner, state) in &partners {
        for r in state.iter().filter(|r| r.files.contains(rel)).filter(gone) {
            let _ = write!(text, "\ndeadhead: cleared in {partner}: {}", r.name);
        }
    }
    suppressed(&accepted, before, rel, text);
    unknown_metrics(analysis, edit.file, rel, text);
    let ours: Vec<Reported> = now
        .iter()
        .map(|(_, r)| r)
        .chain(&accepted)
        .cloned()
        .collect();
    edit.session.save(rel, &ours);
    record_partners(partners, &now, edit, &mut reader);
}

/// Each file other than the edited one that a finding reported on it shared a site with,
/// before or now, with what the session last reported on that file.
fn partner_states(
    before: &[Reported],
    now: &[(&Finding, Reported)],
    edit: &Edit<'_>,
) -> Vec<(String, Vec<Reported>)> {
    let partners: BTreeSet<&String> = before
        .iter()
        .chain(now.iter().map(|(_, r)| r))
        .flat_map(|r| &r.files)
        .filter(|f| **f != edit.rel)
        .collect();
    partners
        .into_iter()
        .map(|p| (p.clone(), edit.session.load(p).unwrap_or_default()))
        .collect()
}

/// Saves for each partner file what the session reported on it, with each finding it shared
/// with the edited file read again from `now`.
fn record_partners(
    partners: Vec<(String, Vec<Reported>)>,
    now: &[(&Finding, Reported)],
    edit: &Edit<'_>,
    reader: &mut Reader<'_>,
) {
    for (partner, state) in partners {
        let mut next: Vec<Reported> = state
            .into_iter()
            .filter(|r| r.suppressed || !r.files.contains(&edit.rel))
            .collect();
        let at = reader.root().join(&partner);
        for (f, r) in now {
            if r.files.contains(&partner) {
                next.push(reader.read(f, &at));
            }
        }
        edit.session.save(&partner, &next);
    }
}

/// The band-fired findings with a site in `file`, each read as the hook reports it there:
/// the unsuppressed with their finding, then those a directive accepts.
fn reported_on<'a>(
    analysis: &'a Analysis,
    file: &Path,
    reader: &mut Reader<'_>,
) -> (Vec<(&'a Finding, Reported)>, Vec<Reported>) {
    let mut now = Vec::new();
    let mut accepted = Vec::new();
    for f in analysis
        .findings
        .iter()
        .filter(|f| f.band_fired() && touches(f, file))
    {
        let reported = reader.read(f, file);
        if f.suppressed {
            accepted.push(reported);
        } else {
            now.push((f, reported));
        }
    }
    (now, accepted)
}

/// Appends a line naming each finding a directive in `rel` accepts that the hook had not
/// reported as accepted `before`, so the agent sees the directive hit the finding it meant,
/// then, when any was reported before, the count of all of them.
fn suppressed(accepted: &[Reported], before: &[Reported], rel: &str, text: &mut String) {
    let named = |a: &&Reported| !before.iter().any(|b| b.suppressed && b.key == a.key);
    let new: Vec<&Reported> = accepted.iter().filter(named).collect();
    for a in &new {
        let _ = write!(text, "\ndeadhead: suppressed: {}", a.name);
    }
    if accepted.len() > new.len() {
        let _ = write!(
            text,
            "\ndeadhead: {} suppressed by deadhead-ignore in {rel}.",
            accepted.len()
        );
    }
}

/// Appends a warning per directive in `file` naming a metric deadhead does not know, so a
/// typo never reads as an accepted finding.
fn unknown_metrics(analysis: &Analysis, file: &Path, rel: &str, text: &mut String) {
    for w in &analysis.warnings {
        if let AnalyzeWarning::UnknownMetric(u) = w
            && Path::new(&u.file) == file
        {
            let _ = write!(
                text,
                "\ndeadhead: warning: {rel}:{}: unknown metric `{}` in suppression directive",
                u.line, u.token
            );
        }
    }
}

/// Blocks the agent from finishing, once, while the working tree has error findings
/// [`RATCHET_BASE`] does not: the ratchet `check --since HEAD` gates on. Nothing when the
/// agent is already continuing because of a stop hook, so it can never loop, and nothing
/// outside a repository, which has no base to ratchet against.
fn stop(event: &Value) -> Result<Option<Value>> {
    if event["stop_hook_active"].as_bool() == Some(true) {
        return Ok(None);
    }
    let Some(cwd) = event["cwd"].as_str() else {
        return Ok(None);
    };
    let Ok(repo) = GitRepository::discover(Path::new(cwd)) else {
        return Ok(None);
    };
    let root = repo.toplevel().to_owned();
    let scan = project_scan(&root)?;
    let registry = Registry::new();
    let gated = errors(&scan.request(None), &registry, Some(RATCHET_BASE))?;
    scan.finish();
    if gated.findings.is_empty() {
        return Ok(None);
    }
    let profiles = resolve_profiles(&scan.config, &registry)?;
    let limits = Limits {
        config: &scan.config,
        files: &profiles,
    };
    let diagnostics = diagnostic_lines(&gated.findings, &root, limits, Shown::default());
    let example = directive_examples(&commented(&diagnostics, &profiles), &root);
    let lines = texts(diagnostics);
    let added = errors_added(gated.findings.len(), lines.len());
    let mut reason = format!(
        "deadhead: the working tree adds {added} that {RATCHET_BASE} does not have, one line \
         per site. Fix each one, or accept it with a deadhead-ignore directive a reviewer will \
         see{example}, before you finish:\n{}",
        listed(
            &lines,
            &format!("deadhead check --since {RATCHET_BASE} ."),
            LINES_BUDGET
        )
    );
    site_rules(&gated.findings, &root, &mut reason);
    skipped_scripts(&gated, &mut reason);
    Ok(Some(json!({ "decision": "block", "reason": reason })))
}

/// Each diagnostic with the line comment token of its file's language, if it has one.
fn commented<'d>(
    diagnostics: &'d [DiagnosticLine],
    profiles: &'d Profiles<'_, Registry>,
) -> Vec<(&'d DiagnosticLine, Option<&'d str>)> {
    diagnostics
        .iter()
        .map(|d| {
            let token = profiles.for_path(&d.file).and_then(|p| p.line_comment());
            (d, token)
        })
        .collect()
}

/// How many error findings the working tree adds, and at how many sites when that differs.
/// A finding with several sites, a duplicate, reads at each one, as the language server
/// publishes it, so the sites are counted apart from the findings.
fn errors_added(findings: usize, sites: usize) -> String {
    let errors = plural(findings, "error");
    if sites == findings {
        errors
    } else {
        format!("{errors} at {}", plural(sites, "site"))
    }
}

/// Appends where a directive goes for each metric among `findings` reported at several
/// sites, since one directive does not always accept every site it lists, then the sites
/// each partly accepted finding still lacks one at, paths relative to `root`.
fn site_rules(findings: &Findings, root: &Path, reason: &mut String) {
    let metrics: BTreeSet<&str> = findings
        .iter()
        .filter(|f| f.locations.len() > 1)
        .map(|f| f.metric.as_str())
        .collect();
    for metric in metrics {
        let _ = write!(reason, "\ndeadhead: {}.", site_rule_note(metric));
    }
    let rel = |file: &str| relative_slashed(Path::new(file), root);
    for f in findings {
        if let (Some(anchor), Some(missing)) = (f.anchor(), unaccepted_note(f, rel)) {
            let at = format!("{}:{}", rel(&anchor.file), anchor.line);
            let _ = write!(reason, "\ndeadhead: {} at {at} is {missing}.", f.metric);
        }
    }
}

/// A clause showing a deadhead-ignore directive for each distinct line comment among
/// `commented`, built from the first line using it. With more than one comment syntax each
/// example names its file, relative to `root`, so a copied example is never a syntax error.
fn directive_examples(commented: &[(&DiagnosticLine, Option<&str>)], root: &Path) -> String {
    let mut seen = Vec::new();
    let firsts: Vec<_> = commented
        .iter()
        .filter(|(_, token)| {
            let new = !seen.contains(token);
            if new {
                seen.push(*token);
            }
            new
        })
        .collect();
    let examples: Vec<String> = match firsts.as_slice() {
        [] => return String::new(),
        [(d, token)] => vec![format!("`{}`", directive_example(&d.metric, *token))],
        _ => firsts
            .iter()
            .map(|(d, token)| {
                format!(
                    "`{}` in {}",
                    directive_example(&d.metric, *token),
                    relative_slashed(&d.file, root)
                )
            })
            .collect(),
    };
    let separator = if examples.len() > 1 { "," } else { "" };
    format!(
        ", such as {}{separator} on its line or the line above",
        examples.join(" or ")
    )
}

/// The project `file` belongs to: its repository's top level, else the agent's working
/// directory when the file sits under it, else the file's own directory.
fn project_root(file: &Path, cwd: Option<&Path>) -> PathBuf {
    if let Ok(repo) = GitRepository::discover(file) {
        return repo.toplevel().to_owned();
    }
    let cwd = cwd.and_then(|c| dunce::canonicalize(c).ok());
    match cwd {
        Some(cwd) if file.starts_with(&cwd) => cwd,
        _ => file.parent().unwrap_or(file).to_owned(),
    }
}

/// Appends a line per repository script the scan skipped, since its findings are missing
/// from what the agent reads.
fn skipped_scripts(analysis: &Analysis, text: &mut String) {
    for s in analysis.findings.skipped_scripts() {
        let _ = write!(text, "\ndeadhead: {s}");
    }
}

/// `lines`, one per line, as many as fit `budget` characters, then a line counting the rest
/// and naming the `command` that prints them all.
fn listed(lines: &[String], command: &str, budget: usize) -> String {
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if out.len() + line.len() + 1 > budget {
            let _ = write!(
                out,
                "deadhead: {} more not shown; `{command}` lists them all.",
                lines.len() - i
            );
            return out;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.pop();
    out
}

fn texts(lines: Vec<DiagnosticLine>) -> Vec<String> {
    lines.into_iter().map(|l| l.text).collect()
}
