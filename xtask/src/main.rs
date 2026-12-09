//! Development tasks, run as `cargo xtask <task>`.
//!
//! - `snapshot [--update]` builds the release `deadhead`, scans every corpus under
//!   `$DEADHEAD_CORPORA` with every rule on, and diffs the per-corpus, per-metric finding
//!   counts against `xtask/corpus-snapshot.tsv`. `--update` rewrites the file instead; a
//!   change that moves findings on purpose commits the new file.
//! - `docs` builds the mdBook under `docs/book` into `book` under cargo's target directory.
//!   It needs `mdbook` on
//!   `PATH`; `cargo nextest run -p deadhead docs::` checks the book's links and commands.

mod snapshot;

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use deadhead_core::{BUILTIN_RULES, OPTIONAL_RULES, Rule, TOGGLEABLE_RELATIONAL};

const USAGE: &str = "usage:
  cargo xtask snapshot [--update]
  cargo xtask docs";

const SNAPSHOT_FILE: &str = "xtask/corpus-snapshot.tsv";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["snapshot"] => run_snapshot(false),
        ["snapshot", "--update"] => run_snapshot(true),
        ["docs"] => build_docs(),
        _ => bail!("{USAGE}"),
    }
}

fn run_snapshot(update: bool) -> Result<()> {
    let workspace = workspace_root();
    let target = target_dir(&workspace)?;
    let bin = build_release(&workspace, &target)?;
    let out = target.join("snapshot");
    std::fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;
    let config = out.join("all-rules.toml");
    std::fs::write(&config, all_rules_toml())
        .with_context(|| format!("writing {}", config.display()))?;
    let current = snapshot::measure(&bin, &config, &corpora_root()?)?;

    let file = workspace.join(SNAPSHOT_FILE);
    if update {
        std::fs::write(&file, snapshot::render(&current))
            .with_context(|| format!("writing {}", file.display()))?;
        println!("wrote {}", file.display());
        return Ok(());
    }
    let text =
        std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    let moved = snapshot::diff(&snapshot::parse(&text)?, &current);
    if moved.is_empty() {
        println!("snapshot matches: {} corpora", current.len());
        return Ok(());
    }
    for line in &moved {
        println!("{line}");
    }
    bail!(
        "{} count(s) moved; if intended, run `cargo xtask snapshot --update` and commit {SNAPSHOT_FILE}",
        moved.len()
    )
}

/// `$DEADHEAD_CORPORA`, the directory holding one checkout per corpus.
fn corpora_root() -> Result<PathBuf> {
    std::env::var_os("DEADHEAD_CORPORA")
        .map(PathBuf::from)
        .context("set DEADHEAD_CORPORA to the directory holding the corpus checkouts")
}

/// Builds the release CLI and returns its path, so the snapshot never reads a stale binary.
fn build_release(workspace: &Path, target: &Path) -> Result<PathBuf> {
    let status = Command::new(cargo())
        .args(["build", "--release", "-q", "-p", "deadhead"])
        .current_dir(workspace)
        .status()
        .context("running cargo build")?;
    if !status.success() {
        bail!("cargo build --release -p deadhead failed ({status})");
    }
    Ok(target
        .join("release")
        .join(format!("deadhead{}", std::env::consts::EXE_SUFFIX)))
}

fn cargo() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// Cargo's target directory as `cargo metadata` resolves it, so `CARGO_TARGET_DIR` and
/// `build.target-dir` are honoured.
fn target_dir(workspace: &Path) -> Result<PathBuf> {
    let output = Command::new(cargo())
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(workspace)
        .output()
        .context("running cargo metadata")?;
    if !output.status.success() {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("parsing cargo metadata")?;
    metadata["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .context("cargo metadata has no target_directory")
}

/// A config turning on every rule a `[rules]` key can toggle.
fn all_rules_toml() -> String {
    let names = BUILTIN_RULES
        .iter()
        .chain(&OPTIONAL_RULES)
        .map(Rule::name)
        .chain(TOGGLEABLE_RELATIONAL);
    let mut text = String::from("[rules]\n");
    for name in names {
        text.push_str(name);
        text.push_str(" = true\n");
    }
    text
}

fn build_docs() -> Result<()> {
    let workspace = workspace_root();
    let book = workspace.join("docs/book");
    let status = Command::new("mdbook")
        .arg("build")
        .arg(&book)
        .arg("--dest-dir")
        .arg(target_dir(&workspace)?.join("book"))
        .status()
        .context("running mdbook; install it with `cargo install mdbook --locked`")?;
    if !status.success() {
        bail!("mdbook build {} failed: {status}", book.display());
    }
    Ok(())
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits one level below the workspace root")
        .to_owned()
}
