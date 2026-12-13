//! Test and bench helpers that several deadhead crates share. Each crate takes this one as a
//! dev-dependency only, so nothing here ships.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

pub mod agreement;
pub mod bench;
pub mod fixtures;
pub mod julia;
pub mod queries;
pub mod repo;
pub mod scan;
pub mod tree;

/// Writes `text` to `path`, creating its parent directories first.
pub fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Creates `dir`, even with no files to hold, and writes each `(name, text)` of `files` in it.
pub fn write_files(dir: &Path, files: &[(&str, &str)]) {
    fs::create_dir_all(dir).unwrap();
    for (name, text) in files {
        fs::write(dir.join(name), text).unwrap();
    }
}

/// Asserts `text` holds every one of `parts`, naming the first one missing.
pub fn assert_contains(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "{part:?} missing from {text}");
    }
}

/// The body of a function whose statements are `n` chained assignments and a return of the
/// last, each line indented four spaces. Julia and Python spell these statements alike, so
/// [`julia::chain`] and its Python twin share it.
pub fn chain_body(name: &str, n: usize) -> String {
    let mut s = String::new();
    for i in 1..=n {
        let _ = writeln!(s, "    {name}{i} = {name}{} + {i}", i - 1);
    }
    let _ = writeln!(s, "    return {name}{n}");
    s
}
