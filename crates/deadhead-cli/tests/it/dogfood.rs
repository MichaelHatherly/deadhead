//! deadhead run on its own source, as Dendro.jl's `test/dogfood.jl` runs it, so complexity
//! cannot regress unnoticed. The gate is `deadhead check --check`: the high-band floor of the
//! unsuppressed findings, percentile-free, with inline `deadhead-ignore` directives applied.
//! Every source root is one corpus, which also exercises cross-file duplicate detection.
//!
//! The scanned set is the shipped and tooling source: every crate's `src` and `xtask`.
//! Tests and fixtures stay out, since many are bad on purpose. The
//! bundled Lua scripts and `.scm` queries stay out too, since deadhead ships no grammar for
//! either.

use crate::support;

use std::fs;
use std::path::{Path, PathBuf};

use support::Cli;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The source roots, relative to the workspace root. Crates are listed from the directory,
/// so a new crate joins the gate without editing this file.
fn source_roots(root: &Path) -> Vec<String> {
    let mut crates: Vec<String> = fs::read_dir(root.join("crates"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| root.join("crates").join(name).join("src").is_dir())
        .map(|name| format!("crates/{name}/src"))
        .collect();
    crates.sort();
    crates.push("xtask/src".to_owned());
    crates
}

#[test]
fn deadhead_passes_its_own_error_floor() {
    let root = workspace_root();
    let roots = source_roots(&root);
    assert!(roots.len() > 5, "{roots:?}");
    let mut args = vec!["check", "--check", "--no-cache"];
    args.extend(roots.iter().map(String::as_str));
    let out = Cli::new().run_in(&root, &args);
    assert!(
        out.status.success(),
        "deadhead check --check failed on its own source:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
