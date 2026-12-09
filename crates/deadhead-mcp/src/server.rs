//! The rmcp handler: the three tools' names, descriptions and input schemas, each call handed
//! to the analysis thread and its answer awaited.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use deadhead_engine::space::{self, Job};
use deadhead_engine::{Environment, GraphArgs, Space, Stats};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::tools::{self, tool_error};

const INSTRUCTIONS: &str = "deadhead flags the functions and files in a codebase most worth a \
    second look, from syntax alone. Call `check` after writing or editing code to see what \
    got long, complex, duplicated or misplaced, with `base` set to the branch point to see \
    only what the edit changed. Call `explain` on a finding before acting on it. A finding \
    marks where to look; judge it against the code before changing anything.";

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum McpError {
    /// The I/O error is part of the message, so it is not also chained as a source.
    #[error("cannot serve {}: {error}", path.display())]
    Root {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error("cannot serve {}: not a directory", .0.display())]
    NotDirectory(PathBuf),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("mcp: {0}")]
    Protocol(String),
    #[error("deadhead: {0}")]
    Engine(String),
}

/// An MCP server over one root, its engine kept warm on an analysis thread across calls.
#[derive(Clone)]
pub struct Server {
    jobs: Sender<Job>,
    tool_router: ToolRouter<Self>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckParams {
    /// Files or directories to report findings in, relative to the server's root: for
    /// example `["src/parser.rs", "src/lexer"]`, or `["."]` for the whole root. Every file under
    /// the root is still measured, so percentiles rank against the whole codebase.
    pub paths: Vec<String>,
    /// A git ref, such as "main" or "HEAD~1". When given, only findings an edit since that
    /// ref touched come back, which shows whether an edit made the code worse: a function's
    /// metric when any line of the function changed, a flag when its own line changed, and
    /// a finding with several sites, such as a duplicate, or a file or directory finding
    /// such as `low_cohesion`, when any one of its sites sits on a changed line. A file or
    /// directory finding's sites are the functions it names, not every line of the file.
    /// Every line of an untracked file counts as changed. When left out, every finding
    /// under `paths` comes back.
    #[serde(default)]
    pub base: Option<String>,
    /// When true, every finding comes back, also those ranked by percentile alone and those
    /// a deadhead-ignore directive accepts. When left out or false, only findings a fixed
    /// threshold fires and no directive accepts come back, as the language server and the
    /// Claude Code hooks show them.
    #[serde(default)]
    pub all: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExplainParams {
    /// The finding as path:line:metric, as `check` lists it, for example
    /// `src/parse.rs:120:cognitive_complexity`.
    pub finding: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphParams {
    /// Which graph to draw: "coupling" (which files reference which), "reachability"
    /// (what the public definitions reach, and the dead code they do not), "clones"
    /// (duplicated code and where its copies sit), or "change" (references an edit added or
    /// removed since `base`).
    #[schemars(extend("enum" = ["coupling", "reachability", "clones", "change"]))]
    pub kind: String,
    /// Files or directories to draw, relative to the server's root. When left out, the
    /// whole root is drawn.
    #[serde(default)]
    pub paths: Option<Vec<String>>,
    /// A git ref to compare against, which the "change" graph needs and the others ignore.
    #[serde(default)]
    pub base: Option<String>,
    /// "file" (the default) draws one node per file; "unit" draws one per function or
    /// type and keeps only the flagged ones and their neighbours.
    #[serde(default)]
    #[schemars(extend("enum" = ["file", "unit"]))]
    pub granularity: Option<String>,
}

impl Server {
    /// A server over the directory `root`, its analysis thread started and idle until the
    /// first call.
    pub fn new(root: &Path, env: Environment) -> Result<Self, McpError> {
        let root = dunce::canonicalize(root).map_err(|error| McpError::Root {
            path: root.to_owned(),
            error,
        })?;
        if !root.is_dir() {
            return Err(McpError::NotDirectory(root));
        }
        let (jobs, _thread) =
            space::spawn(root, env, None).map_err(|e| McpError::Engine(e.to_string()))?;
        Ok(Self {
            jobs,
            tool_router: Self::tool_router(),
        })
    }

    /// Runs `work` on the analysis thread, `None` when the thread has stopped.
    async fn run<R: Send + 'static>(
        &self,
        work: impl for<'a> FnOnce(&mut Space<'a>) -> R + Send + 'static,
    ) -> Option<R> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move |space: &mut Space<'_>| {
            let _ = reply.send(work(space));
        });
        self.jobs.send(job).ok()?;
        answer.await.ok()
    }

    async fn call(
        &self,
        work: impl for<'a> FnOnce(&mut Space<'a>) -> CallToolResult + Send + 'static,
    ) -> CallToolResult {
        self.run(work)
            .await
            .unwrap_or_else(|| tool_error("deadhead: the analysis thread stopped"))
    }

    /// What the engine has done so far, `None` when the analysis thread has stopped.
    pub async fn stats(&self) -> Option<Stats> {
        self.run(|space| space.engine.stats()).await
    }
}

#[tool_router]
impl Server {
    #[tool(
        description = "Find the code under the server's root most worth a second look: long \
        or deeply nested functions, duplicated code, swallowed errors, empty bodies, unused \
        definitions, code that belongs in another file, and dependency cycles. deadhead reads \
        syntax only, without building or running anything, and flags a function when a \
        metric passes a fixed threshold or ranks near the top of this codebase. The first \
        text block counts the findings by band, then gives one line per site, most severe \
        first, as the Claude Code hooks print them: `path:line:col: severity: unit: metric \
        value (band ≥ limit) [metric]`, each ending in `explain: path:line:metric`, the \
        identifier to pass to `explain`. A second text block holds the same findings as \
        deadhead's findings JSON (schema 3). Its `percentile` is the fraction of this \
        codebase's readings of the metric, in the same language, at or below this one: 1 \
        is the highest reading, shown as p100 in the lines, and null means the metric is \
        not ranked, as it is for a metric with fewer than 20 readings in that language. \
        Takes `paths` (required, a list such as [\".\"]), `base` \
        (optional, a git ref: only findings an edit since it touched, by the rule its \
        description gives) and `all` (optional: \
        true adds findings ranked by percentile alone and suppressed ones, which are left \
        out by default). Call it again after each edit: the \
        server keeps its analysis between calls and rereads only files whose bytes changed. \
        Repository scripts nobody has trusted with `deadhead trust` are skipped, and the \
        result says so. A finding marks where to look, not a proven bug."
    )]
    async fn check(&self, Parameters(params): Parameters<CheckParams>) -> CallToolResult {
        self.call(move |space| tools::check(space, &params.paths, params.base, params.all))
            .await
    }

    #[tool(
        description = "Explain one finding from the latest `check`: its lines as `check` \
        prints them, its value and how far it sits from the metric's warn and high limits, \
        its band, its percentile in this codebase or why it has none, every site it covers with the label the \
        scan gave that site (the caught variable, the unused name, the other copy's unit), \
        and what the metric measures. For `nesting_depth` it names the line where nesting \
        peaks and the depth there, and for `cognitive_complexity` the lines that add most \
        to the score with what each adds; no other metric says where inside a unit its \
        reading comes from. A second text block holds the same as JSON. Name the finding \
        as path:line:metric, as `check` lists it; any one site of a finding with several \
        works as the path and line. Takes `finding` (required), for example \
        \"src/parse.rs:120:cognitive_complexity\". Run `check` again first if the code \
        changed, since line numbers move."
    )]
    async fn explain(&self, Parameters(params): Parameters<ExplainParams>) -> CallToolResult {
        self.call(move |space| tools::explain(space, &params.finding))
            .await
    }

    #[tool(
        description = "Draw one of deadhead's graphs of the code under the server's root as a \
        mermaid flowchart: which files reference which, what the public definitions reach, \
        where duplicated code sits, or which references an edit added or removed since a git \
        ref. Read it to decide where new code belongs, or to see what an edit touched, \
        before moving code between files. Takes `kind` (required: coupling, reachability, \
        clones or change), `paths` (optional), `base` (optional, required for change) and \
        `granularity` (optional: file or unit)."
    )]
    async fn graph(&self, Parameters(params): Parameters<GraphParams>) -> CallToolResult {
        let args = GraphArgs {
            kind: params.kind,
            paths: params.paths,
            base: params.base,
            granularity: params.granularity,
        };
        self.call(move |space| tools::graph(space, args)).await
    }
}

#[allow(
    clippy::unused_async_trait_impl,
    reason = "rmcp's `tool_handler` generates the async methods"
)]
#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("deadhead", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// Serves `root` over stdin and stdout until the client disconnects.
pub fn serve_stdio(root: &Path, env: Environment) -> Result<(), McpError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let server = Server::new(root, env)?;
        let running = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| McpError::Protocol(e.to_string()))?;
        running
            .waiting()
            .await
            .map_err(|e| McpError::Protocol(e.to_string()))?;
        Ok(())
    })
}
