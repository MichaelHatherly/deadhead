//! The corpus snapshot: per-corpus, per-metric finding counts over the bench corpora, kept
//! in `xtask/corpus-snapshot.tsv` so a change that moves findings shows up as a diff.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use deadhead_core::Findings;

/// One corpus's state: the commit it was read at and its finding count per metric.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CorpusCounts {
    pub commit: String,
    pub metrics: BTreeMap<String, usize>,
}

/// Every corpus by directory name.
pub type Snapshot = BTreeMap<String, CorpusCounts>;

/// Counts each metric's findings, suppressed ones included, since a directive accepting a
/// finding leaves the finding in the scan.
pub fn count(findings: &Findings) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for f in findings {
        *out.entry(f.metric.clone()).or_default() += 1;
    }
    out
}

/// The snapshot as tab-separated lines: `corpus  commit  <sha>`, then
/// `corpus  metric  count` per metric, corpora and metrics sorted.
pub fn render(snapshot: &Snapshot) -> String {
    let mut out = String::from("# cargo xtask snapshot --update rewrites this file\n");
    for (corpus, counts) in snapshot {
        let _ = writeln!(out, "{corpus}\tcommit\t{}", counts.commit);
        for (metric, n) in &counts.metrics {
            let _ = writeln!(out, "{corpus}\t{metric}\t{n}");
        }
    }
    out
}

pub fn parse(text: &str) -> Result<Snapshot> {
    let mut out = Snapshot::new();
    for line in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let [corpus, key, value] = line.split('\t').collect::<Vec<_>>()[..] else {
            bail!("snapshot line `{line}` is not three tab-separated fields");
        };
        let entry = out.entry(corpus.to_owned()).or_default();
        if key == "commit" {
            value.clone_into(&mut entry.commit);
        } else {
            let n = value
                .parse()
                .with_context(|| format!("count in snapshot line `{line}`"))?;
            entry.metrics.insert(key.to_owned(), n);
        }
    }
    Ok(out)
}

/// One line per difference between the recorded and the current snapshot, empty when they
/// agree.
pub fn diff(recorded: &Snapshot, current: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    let empty = CorpusCounts::default();
    let corpora: std::collections::BTreeSet<&String> =
        recorded.keys().chain(current.keys()).collect();
    for corpus in corpora {
        let was = recorded.get(corpus).unwrap_or(&empty);
        let now = current.get(corpus).unwrap_or(&empty);
        if was.commit != now.commit {
            out.push(format!(
                "{corpus}: corpus at {} where the snapshot read {}",
                or_none(&now.commit),
                or_none(&was.commit)
            ));
        }
        let metrics: std::collections::BTreeSet<&String> =
            was.metrics.keys().chain(now.metrics.keys()).collect();
        for metric in metrics {
            let a = was.metrics.get(metric).copied().unwrap_or(0);
            let b = now.metrics.get(metric).copied().unwrap_or(0);
            if a != b {
                out.push(format!("{corpus}\t{metric}\t{a} -> {b}"));
            }
        }
    }
    out
}

fn or_none(commit: &str) -> &str {
    if commit.is_empty() { "nothing" } else { commit }
}

/// Scans every corpus directory under `root` with `bin` and `config`, one process each.
pub fn measure(bin: &Path, config: &Path, root: &Path) -> Result<Snapshot> {
    let mut dirs: Vec<_> = std::fs::read_dir(root)
        .with_context(|| format!("reading corpora under {}", root.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    dirs.retain(|p| p.is_dir());
    dirs.sort();
    let mut out = Snapshot::new();
    for dir in dirs {
        let name = dir
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let output = Command::new(bin)
            .args(["check", "--no-cache", "--format", "json", "--config"])
            .arg(config)
            .arg(&dir)
            .env("XDG_CONFIG_HOME", config.parent().unwrap_or(root))
            .output()
            .with_context(|| format!("running {}", bin.display()))?;
        if !output.status.success() {
            bail!(
                "{} failed on {name} ({}): {}",
                bin.display(),
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let findings: Findings = serde_json::from_slice(&output.stdout)
            .with_context(|| format!("findings JSON for {name}"))?;
        out.insert(
            name,
            CorpusCounts {
                commit: head(&dir)?,
                metrics: count(&findings),
            },
        );
    }
    Ok(out)
}

fn head(dir: &Path) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .context("running git")?;
    if !output.status.success() {
        bail!("{} is not a git checkout", dir.display());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests;
