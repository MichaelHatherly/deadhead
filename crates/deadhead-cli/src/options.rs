//! The command line as data. Parsing checks shapes, a number where a number goes and no two
//! flags that ask contradictory questions; whether a named path exists is checked where
//! the subcommand runs.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// deadhead - a structural code-quality gate
#[derive(Parser, Debug)]
#[command(name = "deadhead", version, arg_required_else_help = true)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Inspect or empty the digest cache scans read unchanged files from
    Cache {
        #[command(subcommand)]
        command: CacheCommand,
    },
    /// Analyze paths and print the findings
    Check(CheckArgs),
    /// Inspect the configuration a scan resolves
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Print one of the scan's graphs as a mermaid flowchart
    Graph(GraphArgs),
    /// Answer a coding agent's hook: read its event as JSON on stdin, reply on stdout
    Hook {
        #[command(subcommand)]
        agent: HookAgent,
    },
    /// Serve the Language Server Protocol on stdin and stdout
    Lsp(LspArgs),
    /// Serve the Model Context Protocol on stdin and stdout, for coding agents
    Mcp(McpArgs),
    /// Work with the project's pattern rules
    Patterns {
        #[command(subcommand)]
        command: PatternsCommand,
    },
    /// Let a repository's scripts run: record the hash of each script its config declares
    Trust(TrustArgs),
    /// Forget the scripts `deadhead trust` recorded for a repository
    Untrust(UntrustArgs),
}

#[derive(Subcommand, Debug)]
pub enum CacheCommand {
    /// Print where the digest cache lives, its entries and its size
    Info,
    /// Remove every digest cache entry
    Clear,
}

#[derive(Subcommand, Debug)]
pub enum HookAgent {
    /// The hooks of the Claude Code plugin
    ClaudeCode {
        #[command(subcommand)]
        event: ClaudeCodeEvent,
    },
}

#[derive(Subcommand, Debug, Clone, Copy)]
pub enum ClaudeCodeEvent {
    /// After an edit: the edited file's findings, as context for the agent
    PostToolUse,
    /// Before the agent finishes: block once on error findings HEAD does not have
    Stop,
}

#[derive(Subcommand, Debug)]
pub enum PatternsCommand {
    /// Check every pattern rule against its fixtures; exit 1 on any disagreement
    Test(ShowArgs),
}

#[derive(Subcommand, Debug)]
pub enum ConfigCommand {
    /// Print the resolved config for the given paths as .deadhead.toml text
    Show(ShowArgs),
}

/// Where the config comes from, shared by every subcommand that resolves one.
#[derive(Args, Debug, Default)]
pub struct ConfigArgs {
    /// Read <FILE> instead of a discovered .deadhead.toml
    #[arg(long, value_name = "FILE", conflicts_with = "no_config")]
    pub config: Option<PathBuf>,
    /// Ignore every config file, score against the built-in defaults
    #[arg(long)]
    pub no_config: bool,
    /// Index <PATH> as a library to report duplication against, under the display name
    /// <NAME> when given; repeatable, added to the configured libraries
    #[arg(long, value_name = "[NAME=]PATH")]
    pub library: Vec<String>,
}

#[derive(Args, Debug)]
pub struct LspArgs {
    /// Run the repository's scripts without recording trust in them, as
    /// `DEADHEAD_TRUST_REPO=1` does
    #[arg(long)]
    pub trust_repo: bool,
}

#[derive(Args, Debug)]
pub struct McpArgs {
    /// The directory every tool's paths are relative to [default: the working directory]
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
    /// Run the repository's scripts without recording trust in them, as
    /// `DEADHEAD_TRUST_REPO=1` does; each result lists every script that ran this way
    #[arg(long)]
    pub trust_repo: bool,
}

#[derive(Args, Debug)]
pub struct CheckArgs {
    /// Files or directories to analyze, as one corpus
    #[arg(required = true)]
    pub paths: Vec<PathBuf>,
    /// Report only findings an edit since <REF> touched
    #[arg(long, value_name = "REF", conflicts_with = "since")]
    pub base: Option<String>,
    /// Report only error-severity findings <REF> did not already have
    #[arg(long, value_name = "REF")]
    pub since: Option<String>,
    /// Percentile cutoff for corpus-relative flags, 0 or more; above 1 switches them off (default 0.95)
    #[arg(long, value_name = "FLOAT", value_parser = cut)]
    pub cut: Option<f64>,
    #[command(flatten)]
    pub report: ReportArgs,
    /// Exit 1 on any error-severity finding
    #[arg(long)]
    pub check: bool,
    /// Worker threads (default: one per core)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..))]
    pub threads: Option<u16>,
    /// Run the repository's scripts for this run without recording trust in them, as
    /// `DEADHEAD_TRUST_REPO=1` does; the report lists every script that ran this way
    #[arg(long)]
    pub trust_repo: bool,
    /// Digest every file afresh, neither reading nor writing the digest cache
    #[arg(long)]
    pub no_cache: bool,
    #[command(flatten)]
    pub config: ConfigArgs,
}

/// How `check` prints its findings.
#[derive(Args, Debug)]
pub struct ReportArgs {
    /// Output format
    #[arg(long, value_enum, default_value_t = Format::Text)]
    pub format: Format,
    /// List findings their percentile alone fired in the text report too; JSON and github
    /// output always carry them
    #[arg(long)]
    pub all: bool,
    /// Print each scan phase's wall time to stderr once the run is done
    #[arg(long)]
    pub timings: bool,
}

#[derive(Args, Debug)]
pub struct GraphArgs {
    /// The graph to draw
    #[arg(value_enum)]
    pub view: View,
    /// Files or directories to analyze, as one corpus
    #[arg(required = true)]
    pub paths: Vec<PathBuf>,
    /// The revision the change view compares the working tree against
    #[arg(long, value_name = "REF")]
    pub base: Option<String>,
    /// One node per file, or one per unit
    #[arg(long, value_enum, default_value_t = GranularityArg::File)]
    pub granularity: GranularityArg,
    /// Keep every node, or only the findings and their neighbours (auto: findings at unit
    /// granularity, all at file)
    #[arg(long, value_enum, default_value_t = FocusArg::Auto)]
    pub focus: FocusArg,
    /// How many hops of neighbours a focused diagram keeps around a finding
    #[arg(long, value_name = "N", default_value_t = 1)]
    pub context: usize,
    /// Worker threads (default: one per core)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..))]
    pub threads: Option<u16>,
    /// Run the repository's scripts as `check --trust-repo` would, so the scan matches
    #[arg(long)]
    pub trust_repo: bool,
    /// Digest every file afresh, neither reading nor writing the digest cache
    #[arg(long)]
    pub no_cache: bool,
    #[command(flatten)]
    pub config: ConfigArgs,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The corpus reference graph behind misplaced and scattered
    Coupling,
    /// The dead-code graph behind unreferenced
    Reachability,
    /// The duplicate clusters
    Clones,
    /// The edges whose weight moved since --base
    Change,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GranularityArg {
    File,
    Unit,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusArg {
    Auto,
    All,
    Findings,
}

#[derive(Args, Debug)]
pub struct ShowArgs {
    /// Paths whose config to resolve, as `check` would for them
    #[arg(default_value = ".")]
    pub paths: Vec<PathBuf>,
    /// Run the repository's scripts as `check --trust-repo` would, and
    /// note each script that runs only because of it
    #[arg(long)]
    pub trust_repo: bool,
    #[command(flatten)]
    pub config: ConfigArgs,
}

/// Which config's scripts to trust, found as `check` finds it.
#[derive(Args, Debug)]
pub struct TrustTarget {
    /// A path inside the repository whose config declares the scripts
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// Trust the scripts <FILE> declares instead of a discovered .deadhead.toml
    #[arg(long, value_name = "FILE")]
    pub config: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct TrustArgs {
    #[command(flatten)]
    pub target: TrustTarget,
    /// Print every recorded script instead of recording any
    #[arg(long, conflicts_with = "config")]
    pub list: bool,
}

#[derive(Args, Debug)]
#[command(mut_arg("config", |a| a.help(
    "Forget the scripts recorded for <FILE>'s directory instead of the repository's"
)))]
pub struct UntrustArgs {
    #[command(flatten)]
    pub target: TrustTarget,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// The plain-text report
    Text,
    /// GitHub Actions workflow commands, one annotation per finding
    Github,
    /// The findings JSON schema, suppressed findings included
    Json,
}

/// A percentile cutoff of 0 or more, as `cut` in a config file must be.
fn cut(text: &str) -> Result<f64, String> {
    let f: f64 = text.parse().map_err(|e| format!("{e}"))?;
    if f >= 0.0 {
        Ok(f)
    } else {
        Err(format!("{f} is not 0 or more"))
    }
}
