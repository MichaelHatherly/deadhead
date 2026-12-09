//! The `deadhead` binary as the end-to-end tests run it. Every run points `HOME`,
//! `XDG_CONFIG_HOME` and the trust store at an empty directory, so a developer's own config
//! cannot change a result and no test writes it.

#![allow(dead_code, reason = "each test binary uses a different part")]

use std::fmt::Write as _;
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::Duration;

use assert_cmd::Command;
use tempfile::TempDir;

pub struct Cli {
    pub home: TempDir,
}

impl Cli {
    pub fn new() -> Self {
        Self {
            home: TempDir::new().unwrap(),
        }
    }

    /// The `DEADHEAD_CACHE_DIR` every run is given.
    pub fn cache_dir(&self) -> std::path::PathBuf {
        self.home.path().join("cache")
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.run_with(args, None)
    }

    /// [`Self::run`] from the working directory `dir`.
    pub fn run_in(&self, dir: &Path, args: &[&str]) -> Output {
        self.command(args, None).current_dir(dir).output().unwrap()
    }

    /// [`Self::run`] with `stdin` as its standard input.
    pub fn run_stdin(&self, args: &[&str], stdin: &str) -> Output {
        self.command(args, None)
            .write_stdin(stdin)
            .output()
            .unwrap()
    }

    /// [`Self::run`] with `DEADHEAD_TRUST_REPO` set to `trust_repo`, and unset otherwise.
    pub fn run_with(&self, args: &[&str], trust_repo: Option<&str>) -> Output {
        self.command(args, trust_repo).output().unwrap()
    }

    /// [`Self::run`] with `key` set to `value`, killed after `limit` if it has not exited.
    pub fn run_env(&self, args: &[&str], key: &str, value: &str, limit: Duration) -> Output {
        self.command(args, None)
            .env(key, value)
            .timeout(limit)
            .output()
            .unwrap()
    }

    /// [`Self::run`] writing to a pipe whose reading end is already closed, as `deadhead ... |
    /// head -1` leaves it once `head` exits.
    pub fn run_into_closed_pipe(&self, args: &[&str]) -> Output {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let mut command = self.std_command(args, None);
        command.stdout(writer).stderr(Stdio::piped());
        command.output().unwrap()
    }

    fn command(&self, args: &[&str], trust_repo: Option<&str>) -> Command {
        Command::from_std(self.std_command(args, trust_repo))
    }

    fn std_command(&self, args: &[&str], trust_repo: Option<&str>) -> std::process::Command {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_deadhead"));
        command.env_remove("DEADHEAD_TRUST_REPO");
        if let Some(value) = trust_repo {
            command.env("DEADHEAD_TRUST_REPO", value);
        }
        command
            .env("HOME", self.home.path())
            .env("XDG_CONFIG_HOME", self.home.path())
            .env("DEADHEAD_CACHE_DIR", self.cache_dir())
            .env(
                "DEADHEAD_TRUST_STORE",
                self.home.path().join("trust/store.toml"),
            )
            .args(args);
        command
    }

    /// A fresh environment that has run `deadhead trust` on `root`.
    pub fn trusting(root: &Path) -> Self {
        let cli = Self::new();
        let out = cli.run(&["trust", s(root)]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        cli
    }

    pub fn code(&self, args: &[&str]) -> i32 {
        self.run(args).status.code().unwrap()
    }

    pub fn stdout(&self, args: &[&str]) -> String {
        String::from_utf8(self.run(args).stdout).unwrap()
    }
}

pub fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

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

/// A module of `n` small functions holding one to three decisions each, all called from
/// `run`, so a scan holds enough per-unit readings to rank, spread out rather than tied at
/// one value. Pads of one size copy one shape, so each accepts the `duplicate` finding that
/// would otherwise trip the gate.
pub fn padding(n: usize) -> String {
    let calls: Vec<String> = (1..=n).map(|i| format!("pad{i}(1)")).collect();
    let defs = (1..=n).fold(String::new(), |mut out, i| {
        let body = (0..=i % 3).rev().fold("1".to_owned(), |e, j| {
            format!("(x > {} ? {e} : {j})", i + j)
        });
        let _ = writeln!(out, "# deadhead-ignore: duplicate\npad{i}(x) = {body}");
        out
    });
    let calls: Vec<&str> = calls.iter().map(String::as_str).collect();
    modsrc(&calls, &defs)
}

#[path = "../../../../deadhead-git/tests/it/support/repo.rs"]
pub mod repo;
