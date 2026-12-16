//! `deadhead config show`, and the config resolution every subcommand shares. Paths, the
//! config file and library directories are checked here, at the boundary, so a bad one is
//! a clean usage error.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use deadhead_core::{
    Config, ConfigSources, Library, Overrides, Repository, discover_config, global_config_path,
    pattern_dirs, resolve_profiles,
};
use deadhead_git::GitRepository;
use deadhead_grammars::Registry;
use deadhead_lua::{Verdict, scan_trust};

use crate::options::{ConfigArgs, ShowArgs};
use crate::stdout;

/// Prints the config `check` would resolve for the same paths and flags, followed by a
/// comment for each script rule `check` would skip as untrusted, and one for each it would
/// run only under `--trust-repo`.
pub fn show_config(args: &ShowArgs) -> Result<bool> {
    require_paths(&args.paths)?;
    let repo = GitRepository::discover(&args.paths[0]).ok();
    let config = resolve_config(&args.paths, &args.config, repo.as_ref())?;
    resolve_profiles(&config, &Registry::new())?;
    let trust = scan_trust(args.trust_repo)?;
    let mut text = config.to_toml();
    for spec in config.scripts() {
        if !config.rule_enabled(&spec.name, true) {
            continue;
        }
        let (rule, script) = (&spec.name, spec.path.display());
        match trust.check(spec) {
            Verdict::Trusted => {}
            Verdict::OptedIn(reason) => {
                let _ = writeln!(
                    text,
                    "# trusted for this run: rule `{rule}` (script {script}) runs without \
                     recorded trust: {reason}"
                );
            }
            Verdict::Untrusted(reason) => {
                let _ = writeln!(
                    text,
                    "# skipped: rule `{rule}` (script {script}) will not run: {reason}"
                );
            }
        }
    }
    stdout::print(&text)?;
    Ok(true)
}

pub fn require_paths(paths: &[PathBuf]) -> Result<()> {
    for path in paths {
        if !path.exists() {
            bail!("no such path: {}", path.display());
        }
    }
    Ok(())
}

/// The cascade for `paths`, or the built-in defaults under `--no-config`, with the
/// `--library` flags added to the configured libraries. Added rather than replacing, so a
/// project declares its libraries in `.deadhead.toml` and a one-off scan adds to them.
pub fn resolve_config(
    paths: &[PathBuf],
    args: &ConfigArgs,
    repo: Option<&GitRepository>,
) -> Result<Config> {
    let flagged = args
        .library
        .iter()
        .map(|value| flag_library(value))
        .collect::<Result<Vec<_>>>()?;
    let config = if args.no_config {
        Config::default()
    } else {
        let loaded = discover_config(paths, &config_sources(args, repo))?;
        for w in &loaded.warnings {
            eprintln!("warning: {w}");
        }
        if let Some(ignored) = &loaded.ignored {
            eprintln!("warning: {ignored}");
        }
        loaded.config
    };
    if flagged.is_empty() {
        return Ok(config);
    }
    let mut libraries = config.libraries().to_vec();
    libraries.extend(flagged);
    Ok(config.with_overrides(&Overrides {
        libraries: Some(libraries),
        ..Overrides::default()
    }))
}

/// The config files the cascade reads: the user-global one, then `--config` or the repo's.
pub fn config_sources(args: &ConfigArgs, repo: Option<&GitRepository>) -> ConfigSources {
    ConfigSources {
        global: global_config_path(),
        toplevel: repo.map(|r| r.toplevel().to_owned()),
        explicit: args.config.clone(),
    }
}

/// The directories pattern-rule queries are read from, beside the config files read;
/// none under `--no-config`, which declares no rule to read them for.
pub fn resolve_pattern_dirs(
    paths: &[PathBuf],
    args: &ConfigArgs,
    repo: Option<&GitRepository>,
    config: &Config,
) -> Vec<PathBuf> {
    if args.no_config {
        return Vec::new();
    }
    pattern_dirs(config, &config_sources(args, repo), paths)
}

/// A `--library` value, `[NAME=]PATH`, split on the first `=` so a Windows path keeps its
/// drive letter. A directory that does not exist is an error: a library resolving to
/// nothing would turn its gate off and report a clean run.
fn flag_library(value: &str) -> Result<Library> {
    let (name, path) = value.split_once('=').unwrap_or(("", value));
    if !Path::new(path).is_dir() {
        bail!("no such library directory: {path}");
    }
    let library = if name.is_empty() {
        Library::from_roots(&[path], Vec::new())
    } else {
        Library::new(name, &[path], Vec::new())
    };
    library.with_context(|| format!("--library {value}"))
}
