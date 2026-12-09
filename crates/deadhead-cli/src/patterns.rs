//! `deadhead patterns test`: every pattern rule checked against its fixtures, so a project
//! gates its own rules in CI the way it gates its code.

use std::fmt::Write as _;

use anyhow::Result;
use deadhead_core::{PredicateRegistry, check_patterns, script_predicates};
use deadhead_git::GitRepository;
use deadhead_grammars::Registry;
use deadhead_lua::{LuaHost, scan_trust};

use crate::config::{require_paths, resolve_config, resolve_pattern_dirs};
use crate::options::ShowArgs;
use crate::stdout;

/// Prints each disagreement between a fixture and its rule, then a count. Returns whether
/// every rule matched its fixtures. A rule calling a predicate script that may not run is
/// left untested and named on stderr, as `check` leaves it out and names it.
pub fn test_patterns(args: &ShowArgs) -> Result<bool> {
    require_paths(&args.paths)?;
    let repo = GitRepository::discover(&args.paths[0]).ok();
    let config = resolve_config(&args.paths, &args.config, repo.as_ref())?;
    let dirs = resolve_pattern_dirs(&args.paths, &args.config, repo.as_ref(), &config);
    let host = LuaHost::new(scan_trust(args.trust_repo)?);
    let predicates = script_predicates(&config, Some(&host), &PredicateRegistry::builtin())?;
    for s in &predicates.skipped {
        eprintln!("warning: {s}");
    }
    for s in &predicates.opted_in {
        eprintln!("warning: {s}");
    }
    let tested = check_patterns(&config, &dirs, &Registry::new(), &predicates.registry)?;
    for s in &tested.skipped {
        eprintln!("warning: {s}");
    }
    let failures = tested.failures;
    if failures.is_empty() {
        let verdict = if config.patterns().is_empty() {
            "No pattern rules declared."
        } else {
            "Pattern rules match their fixtures."
        };
        stdout::print(&format!("{verdict}\n"))?;
        return Ok(true);
    }
    let mut out = String::new();
    for f in &failures {
        writeln!(out, "{f}")?;
    }
    writeln!(out, "{} pattern fixture failure(s)", failures.len())?;
    stdout::print(&out)?;
    Ok(false)
}
