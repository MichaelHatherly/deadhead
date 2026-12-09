//! `deadhead trust` and `deadhead untrust`. A
//! repository's scripts run only once trusted; the store lives beside the user-global
//! config, or at `$DEADHEAD_TRUST_STORE`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use deadhead_core::{Config, Repository, global_config_path};
use deadhead_git::GitRepository;
use deadhead_lua::{Trust, TrustStore, trust_store_path};

use crate::config::{require_paths, resolve_config};
use crate::options::{ConfigArgs, TrustArgs, TrustTarget, UntrustArgs};
use crate::stdout;

fn store_path() -> Result<PathBuf> {
    trust_store_path().context("no place for the trust store: set HOME or DEADHEAD_TRUST_STORE")
}

/// Records the target config's repository scripts, or with `--list` prints the store.
pub fn trust(args: &TrustArgs) -> Result<bool> {
    let path = store_path()?;
    let mut store = TrustStore::load(&path)?;
    let out = if args.list {
        listing(&store)
    } else {
        record(&args.target, &mut store, &path)?
    };
    stdout::print(&out)?;
    Ok(true)
}

/// Every trusted root with each of its scripts and the hash it was trusted at.
fn listing(store: &TrustStore) -> String {
    let mut out = String::new();
    for (root, scripts) in store.roots() {
        let _ = writeln!(out, "{}", root.display());
        for (script, hash) in scripts {
            let _ = writeln!(out, "  {script}  {hash}");
        }
    }
    out
}

/// Records the scripts of `target`'s config that need trust in `store`, saved at `path`,
/// and says which roots now hold them.
fn record(target: &TrustTarget, store: &mut TrustStore, path: &Path) -> Result<String> {
    let mut out = String::new();
    let config = target_config(target)?;
    let policy = Trust::new(TrustStore::default(), global_config_path());
    let specs: Vec<_> = config
        .scripts()
        .iter()
        .filter(|s| policy.needs_trust(s))
        .collect();
    if specs.is_empty() {
        let _ = writeln!(
            out,
            "no repository scripts to trust for {}",
            target.path.display()
        );
        return Ok(out);
    }
    let roots = store.trust(specs)?;
    store.save(path)?;
    for (root, scripts) in store.roots().filter(|(r, _)| roots.iter().any(|t| t == r)) {
        let _ = writeln!(out, "trusted scripts under {}:", root.display());
        for script in scripts.keys() {
            let _ = writeln!(out, "  {script}");
        }
    }
    Ok(out)
}

/// Drops what the store recorded for the target config's directory.
pub fn untrust(args: &UntrustArgs) -> Result<bool> {
    let path = store_path()?;
    let mut store = TrustStore::load(&path)?;
    let root = target_root(&args.target);
    let message = if store.untrust(&root) {
        store.save(&path)?;
        format!("untrusted scripts under {}\n", root.display())
    } else {
        format!("nothing trusted under {}\n", root.display())
    };
    stdout::print(&message)?;
    Ok(true)
}

/// The config `check` would resolve for the target path, or the named file.
fn target_config(target: &TrustTarget) -> Result<Config> {
    let paths = [target.path.clone()];
    require_paths(&paths)?;
    let repo = GitRepository::discover(&target.path).ok();
    let args = ConfigArgs {
        config: target.config.clone(),
        no_config: false,
        library: Vec::new(),
    };
    resolve_config(&paths, &args, repo.as_ref())
}

/// The directory a target's config sits in, the root its scripts are recorded under:
/// the named file's, else the repository's top level, else the path's own directory.
fn target_root(target: &TrustTarget) -> PathBuf {
    let dir = match &target.config {
        Some(file) => file.parent().unwrap_or(Path::new(".")).to_owned(),
        None => match GitRepository::discover(&target.path) {
            Ok(repo) => repo.toplevel().to_owned(),
            Err(_) if target.path.is_dir() => target.path.clone(),
            Err(_) => target.path.parent().unwrap_or(Path::new(".")).to_owned(),
        },
    };
    if dir.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        dir
    }
}
