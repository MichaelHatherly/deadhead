//! Julia sources built to a shape a test needs.

use std::fmt::Write as _;

use crate::chain_body;

/// A module exporting `run`, which calls each of `calls`, around `defs`.
pub fn modsrc(calls: &[&str], defs: &str) -> String {
    format!(
        "module M\nexport run\nrun() = ({})\n{defs}\nend\n",
        calls.join("; ")
    )
}

/// A function nesting six `if` blocks, so its nesting depth trips the high band.
pub fn deepfn(name: &str) -> String {
    let mut body = format!("return {name}0");
    for i in (1..=6).rev() {
        body = format!("if {name}0 > {i}\n{body}\nend");
    }
    format!("function {name}({name}0)\n{body}\nend\n")
}

/// A function of `n` guard clauses, each `if` returning early, so its cyclomatic complexity
/// is `n + 1`.
pub fn guards(name: &str, n: usize) -> String {
    let mut src = format!("function {name}({name}0)\n");
    for i in 1..=n {
        let _ = writeln!(src, "    if {name}0 > {i}\n        return {i}\n    end");
    }
    src + "    return 0\nend\n"
}

/// A function whose body is `n` chained assignments. Two with different names are renamed
/// clones; each statement adds 7 named nodes.
pub fn chain(name: &str, n: usize) -> String {
    format!("function {name}({name}0)\n{}end\n", chain_body(name, n))
}
