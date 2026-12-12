//! The `deadhead` command-line tool: parse the arguments, run the subcommand, and turn its
//! outcome into an exit code. 0 is a clean run, 1 a usage error, an input error, or a
//! `--check` gate with findings left.

mod cache;
mod check;
mod config;
mod graph;
mod hook;
mod hook_state;
mod options;
mod patterns;
mod scan;
mod stdout;
mod timings;
mod trust;

use std::io::Write;
use std::process::ExitCode;

use clap::Parser;
use clap::error::ErrorKind;

use options::{Cli, Command, ConfigCommand, LspArgs, McpArgs, PatternsCommand};

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            let _ = e.print();
            let shown = matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion);
            return ExitCode::from(u8::from(!shown));
        }
    };
    let timings = matches!(&cli.command, Command::Check(args) if args.report.timings);
    let tracing = timings::install(timings);
    let outcome = cli.command.run();
    tracing.finish();
    match outcome {
        Ok(passed) => ExitCode::from(u8::from(!passed)),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "error: {e:#}");
            ExitCode::from(1)
        }
    }
}

impl Command {
    /// Runs the subcommand and returns whether it passed.
    // deadhead-ignore: cyclomatic -- one arm per subcommand, each a single call
    fn run(self) -> anyhow::Result<bool> {
        match self {
            Command::Cache { command } => cache::run(&command),
            Command::Check(args) => check::run(&args),
            Command::Config {
                command: ConfigCommand::Show(args),
            } => config::show_config(&args),
            Command::Graph(args) => graph::run(&args),
            Command::Hook { agent } => hook::run(&agent),
            Command::Lsp(args) => lsp(&args),
            Command::Mcp(args) => mcp(&args),
            Command::Patterns {
                command: PatternsCommand::Test(args),
            } => patterns::test_patterns(&args),
            Command::Trust(args) => trust::trust(&args),
            Command::Untrust(args) => trust::untrust(&args),
        }
    }
}

/// `deadhead lsp`: serves until the client exits, in the environment `check` scans in.
fn lsp(args: &LspArgs) -> anyhow::Result<bool> {
    let env = deadhead_engine::Environment::from_process(args.trust_repo)?;
    deadhead_lsp::serve_stdio(&env)?;
    Ok(true)
}

/// `deadhead mcp`: serves until the client disconnects, over `--root` or the working
/// directory, in the environment `check` scans in.
fn mcp(args: &McpArgs) -> anyhow::Result<bool> {
    let env = deadhead_engine::Environment::from_process(args.trust_repo)?;
    let root = match &args.root {
        Some(root) => root.clone(),
        None => std::env::current_dir()?,
    };
    deadhead_mcp::serve_stdio(&root, env)?;
    Ok(true)
}
