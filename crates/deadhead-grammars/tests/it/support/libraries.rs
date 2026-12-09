//! Fixtures for the cross-corpus tests: a project root and a library root written from
//! inline sources, and the function shapes Dendro.jl's library items compare.
#![allow(dead_code, reason = "each test binary uses a different subset")]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// A function whose body is `n` chained assignments; each statement adds 7 named nodes.
pub fn chain(name: &str, n: usize) -> String {
    let mut s = format!("function {name}({name}0)\n");
    for i in 1..=n {
        let _ = writeln!(s, "    {name}{i} = {name}{} + {i}", i - 1);
    }
    let _ = write!(s, "    return {name}{n}\nend\n");
    s
}

/// [`chain`] in Python.
pub fn pychain(name: &str, n: usize) -> String {
    let mut s = format!("def {name}({name}0):\n");
    for i in 1..=n {
        let _ = writeln!(s, "    {name}{i} = {name}{} + {i}", i - 1);
    }
    let _ = writeln!(s, "    return {name}{n}");
    s
}

/// [`chain`]'s body behind a guard, so the inner block has the shape of a whole `chain`
/// function's body while the enclosing function is larger. `pad` prepends that many
/// further statements, pushing the enclosing function into a higher size band.
pub fn nested_chain(name: &str, n: usize, pad: usize) -> String {
    let mut s = format!("function {name}({name}0)\n    {name}x = {name}0 + 0\n");
    for i in 1..=pad {
        let _ = writeln!(s, "    {name}p{i} = {name}x + {i}");
    }
    let _ = writeln!(s, "    if {name}0 > 0");
    for i in 1..=n {
        let _ = writeln!(s, "        {name}{i} = {name}{} + {i}", i - 1);
    }
    let _ = write!(
        s,
        "        return {name}{n}\n    end\n    return {name}x\nend\n"
    );
    s
}

/// A function of `n` guard clauses, a shape unlike [`chain`].
pub fn guards(name: &str, n: usize) -> String {
    let mut s = format!("function {name}({name}0)\n");
    for i in 1..=n {
        let _ = writeln!(s, "    if {name}0 > {i}\n        return {i}\n    end");
    }
    s.push_str("    return 0\nend\n");
    s
}

/// A single-file Julia library module whose `exports` name its public API.
pub fn libmod(exports: &[&str], defs: &str) -> String {
    let mut s = String::from("module Dep\n");
    for e in exports {
        let _ = writeln!(s, "export {e}");
    }
    let _ = write!(s, "\n{defs}\nend\n");
    s
}

/// `dir/proj/src` and `dir/dep/src`, each holding the named sources.
pub fn library_corpus(
    dir: &Path,
    project: &[(&str, &str)],
    library: &[(&str, &str)],
) -> (PathBuf, PathBuf) {
    let proj = dir.join("proj").join("src");
    let lib = dir.join("dep").join("src");
    fs::create_dir_all(&proj).unwrap();
    fs::create_dir_all(&lib).unwrap();
    for (name, src) in project {
        fs::write(proj.join(name), src).unwrap();
    }
    for (name, src) in library {
        fs::write(lib.join(name), src).unwrap();
    }
    (proj, lib)
}

/// The cache entries under `dir`, the sweep stamp left out.
pub fn cache_entries(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != deadhead_core::REFERENCE_SWEEP_STAMP)
        .collect();
    names.sort();
    names
}
