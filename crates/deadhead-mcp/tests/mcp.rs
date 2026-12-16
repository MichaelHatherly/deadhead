//! The server driven through rmcp's client over an in-process duplex pipe: each tool, its
//! errors, the warm engine behind repeated calls, and the trust policy for repo scripts.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use deadhead_core::{Findings, SkipReason, SkippedFile};
use deadhead_engine::Environment;
use deadhead_mcp::Server;
use rmcp::model::{CallToolRequestParams, CallToolResult, Tool};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use tempfile::TempDir;

const EMPTY: &str = "function f()\nend\n";
const PLAIN: &str = "function g(x)\n    x + 1\nend\n";

/// `n` small functions of one to three parameters, each holding one decision per parameter
/// on a line of its own, so a scan holds enough per-unit readings to rank, spread out rather
/// than tied at one value. Pads of one size copy one shape, so each accepts the `duplicate`
/// finding it would otherwise raise.
fn padding(n: usize) -> String {
    (1..=n).fold(String::new(), |mut out, i| {
        let params = &["x", "y", "z"][..=i % 3];
        let _ = writeln!(
            out,
            "# deadhead-ignore: duplicate\nfunction pad{i}({})",
            params.join(", ")
        );
        for (j, p) in params.iter().enumerate() {
            let _ = writeln!(out, "    {p} > {} ? 1 : {j}", i + j);
        }
        out.push_str("end\n");
        out
    })
}

/// A function long and branchy enough to clear the clone floor.
const BRANCHY: &str = "function walk(xs, limit)
    total = 0
    for x in xs
        if x > limit
            total += x * 2
        elseif x < 0
            total -= x
        else
            total += 1
        end
    end
    while total > 100
        total = total ÷ 2
    end
    return total
end
";

const TODO_LUA: &str = r#"
local M = { layout = 3 }
function M.measure(t)
  local out = {}
  for n in t:nodes("comment") do
    if t:text(n):find("TODO") then out[#out + 1] = n end
  end
  return out
end
return M
"#;

struct World {
    tmp: TempDir,
}

impl World {
    fn new(files: &[(&str, &str)]) -> Self {
        let world = Self {
            tmp: TempDir::new().unwrap(),
        };
        for (rel, text) in files {
            world.write(rel, text);
        }
        world
    }

    fn root(&self) -> PathBuf {
        dunce::canonicalize(self.tmp.path()).unwrap()
    }

    fn write(&self, rel: &str, text: &str) {
        deadhead_testkit::write(&self.root().join(rel), text);
    }

    /// Initialises a repository at the root and commits `paths` as its first commit.
    fn commit(&self, paths: &[&str]) {
        let repo = git2::Repository::init(self.root()).unwrap();
        let mut index = repo.index().unwrap();
        index
            .add_all(paths, git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = git2::Signature::now("t", "t@example.com").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
            .unwrap();
    }

    fn env(&self) -> Environment {
        Environment {
            global_config: None,
            trust_store: Some(self.root().join("trust.toml")),
            opt_in: None,
            cache_dir: None,
        }
    }
}

struct Session {
    server: Server,
    client: RunningService<RoleClient, ()>,
}

impl Session {
    async fn start(world: &World) -> Self {
        Self::start_in(&world.root(), world.env()).await
    }

    async fn start_in(root: &Path, env: Environment) -> Self {
        let server = Server::new(root, env).unwrap();
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        let serving = server.clone();
        tokio::spawn(async move {
            let running = serving.serve(theirs).await.unwrap();
            let _ = running.waiting().await;
        });
        let client = ().serve(ours).await.unwrap();
        Self { server, client }
    }

    async fn call(&self, tool: &'static str, args: Value) -> CallToolResult {
        let Value::Object(args) = args else {
            panic!("arguments are an object")
        };
        let params = CallToolRequestParams::new(tool).with_arguments(args);
        self.client.call_tool(params).await.unwrap()
    }

    async fn ok(&self, tool: &'static str, args: Value) -> CallToolResult {
        self.marked(tool, args, false).await
    }

    async fn error(&self, tool: &'static str, args: Value) -> String {
        text(&self.marked(tool, args, true).await)
    }

    /// The text `explain` answers for `finding`.
    async fn explained(&self, finding: &str) -> String {
        text(&self.ok("explain", json!({ "finding": finding })).await)
    }

    /// The result of calling `tool`, asserted to be marked an error or not as `error` says.
    async fn marked(&self, tool: &'static str, args: Value, error: bool) -> CallToolResult {
        let result = self.call(tool, args).await;
        assert_eq!(result.is_error, Some(error), "{}", text(&result));
        result
    }
}

/// The text an agent reads first: the result's first content block.
fn text(result: &CallToolResult) -> String {
    result.content[0].as_text().unwrap().text.clone()
}

/// The JSON a result carries in its second content block. Claude Code hands the model a
/// result's `structuredContent` in place of its text, so the server sends none.
fn structured(result: &CallToolResult) -> Value {
    assert!(result.structured_content.is_none());
    serde_json::from_str(&result.content[1].as_text().unwrap().text).unwrap()
}

fn findings(result: &CallToolResult) -> Findings {
    serde_json::from_value(structured(result)).unwrap()
}

fn has(findings: &Findings, file: &str, metric: &str) -> bool {
    findings
        .iter()
        .any(|f| f.metric == metric && f.locations.iter().any(|l| l.file == file))
}

/// The tools a server over a one-file root lists.
async fn listed_tools() -> Vec<Tool> {
    let world = World::new(&[("src/a.jl", EMPTY)]);
    let session = Session::start(&world).await;
    session.client.list_all_tools().await.unwrap()
}

/// The tool named `name` among [`listed_tools`].
async fn listed_tool(name: &str) -> Tool {
    let tools = listed_tools().await;
    tools.into_iter().find(|t| t.name == name).unwrap()
}

fn description(tool: &Tool) -> &str {
    tool.description.as_deref().unwrap()
}

/// Each tool's description runs past a line, and the schema describes each parameter.
fn assert_every_tool_described(tools: &[Tool]) {
    for tool in tools {
        assert!(description(tool).len() > 100, "{}", tool.name);
        let properties = tool.input_schema.get("properties").unwrap();
        for (name, property) in properties.as_object().unwrap() {
            assert!(
                property.get("description").is_some(),
                "{}.{name}",
                tool.name
            );
        }
    }
}

fn assert_every_required_parameter_named(tools: &[Tool]) {
    for tool in tools {
        let description = description(tool);
        let required = tool.input_schema["required"].as_array().unwrap();
        for name in required {
            let name = name.as_str().unwrap();
            assert!(
                description.contains(&format!("`{name}` (required")),
                "{}: {description}",
                tool.name
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_offers_three_described_tools() {
    let world = World::new(&[("src/a.jl", EMPTY)]);
    let session = Session::start(&world).await;
    let info = session.client.peer_info().unwrap();
    assert!(info.instructions.as_deref().unwrap().contains("check"));
    let tools = session.client.list_all_tools().await.unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    names.sort_unstable();
    assert_eq!(names, ["check", "explain", "graph"]);
    assert_every_tool_described(&tools);
}

// An agent guesses a required parameter wrong unless each description names the ones
// the schema requires.
#[tokio::test(flavor = "multi_thread")]
async fn each_tool_names_the_parameters_it_requires() {
    assert_every_required_parameter_named(&listed_tools().await);
}

// `explain` promises line evidence for the two metrics it reads it for, and no others.
#[tokio::test(flavor = "multi_thread")]
async fn explain_promises_line_evidence_for_two_metrics_only() {
    let says = description(&listed_tool("explain").await).to_owned();
    assert!(says.contains("the line where nesting peaks"), "{says}");
    assert!(says.contains("no other metric"), "{says}");
}

#[tokio::test(flavor = "multi_thread")]
async fn check_describes_the_percentile_and_the_rank_floor() {
    let says = description(&listed_tool("check").await).to_owned();
    // `percentile: 1` read as ambiguous: the tool says what the number is.
    assert!(
        says.contains("`percentile` is the fraction of this codebase's readings"),
        "{says}"
    );
    // The description states the rank floor as the constant the scan applies.
    assert!(
        says.contains(&format!(
            "fewer than {} readings in that language",
            deadhead_core::MIN_RANK_SAMPLES
        )),
        "{says}"
    );
}

// A file finding such as low_cohesion stayed under `base` with its anchor line
// unchanged: the description states the rule for each kind of finding.
#[tokio::test(flavor = "multi_thread")]
async fn check_describes_what_base_keeps_for_each_kind_of_finding() {
    let check = listed_tool("check").await;
    let base = check.input_schema["properties"]["base"]["description"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for rule in [
        "a function's metric when any line of the function changed",
        "a flag when its own line changed",
        "a finding with several sites, such as a duplicate, or a file or directory finding \
         such as `low_cohesion`, when any one of its sites sits on a changed line",
    ] {
        assert!(base.contains(rule), "{base}");
    }
    let says = description(&check);
    assert!(
        says.contains("only findings an edit since it touched"),
        "{says}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn graph_lists_the_kinds_it_draws() {
    let graph = listed_tool("graph").await;
    let kinds = &graph.input_schema["properties"]["kind"]["enum"];
    assert_eq!(
        kinds,
        &json!(["coupling", "reachability", "clones", "change"])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn check_returns_the_findings_json_and_a_summary() {
    let world = World::new(&[("src/a.jl", EMPTY), ("src/c.jl", "x = 1\n")]);
    let session = Session::start(&world).await;
    let result = session.ok("check", json!({ "paths": ["."] })).await;
    let all = findings(&result);
    assert!(has(&all, "src/a.jl", "empty_body"));
    let summary = text(&result);
    let count = format!("{} findings under the root", all.len());
    assert!(summary.starts_with(&count), "{summary}");
    // Each line reads as the hooks and the language server put it, then names the
    // identifier `explain` takes.
    let line = summary
        .lines()
        .find(|l| l.starts_with("src/a.jl:1:1: error: "))
        .unwrap_or_else(|| panic!("{summary}"));
    assert!(
        line.ends_with("[empty_body]  explain: src/a.jl:1:empty_body"),
        "{line}"
    );

    let scoped = session.ok("check", json!({ "paths": ["src/c.jl"] })).await;
    assert!(findings(&scoped).is_empty());
    assert!(
        text(&scoped).starts_with("No findings"),
        "{}",
        text(&scoped)
    );
}

/// A root holding an empty body, one a directive accepts, a plain function and a branchy one.
fn accepted_world() -> World {
    World::new(&[
        ("src/a.jl", EMPTY),
        (
            "src/b.jl",
            "# deadhead-ignore: empty_body\nfunction g()\nend\n",
        ),
        ("src/c.jl", PLAIN),
        ("src/d.jl", BRANCHY),
    ])
}

// By default `check` returns what the language server and the hooks show: findings an
// absolute band fired, unsuppressed. `all` returns the rest, the percentile-only and the
// suppressed, and the summary says how many were left out.
#[tokio::test(flavor = "multi_thread")]
async fn check_returns_band_fired_findings_unless_asked_for_all() {
    let world = accepted_world();
    let session = Session::start(&world).await;
    let result = session.ok("check", json!({ "paths": ["."] })).await;
    let shown = findings(&result);
    assert!(has(&shown, "src/a.jl", "empty_body"));
    assert!(
        shown.iter().all(|f| f.band_fired() && !f.suppressed),
        "{shown:?}"
    );
    let summary = text(&result);
    assert!(summary.contains("`all: true`"), "{summary}");
}

#[tokio::test(flavor = "multi_thread")]
async fn check_with_all_lists_a_suppressed_finding_as_a_hint() {
    let world = accepted_world();
    let session = Session::start(&world).await;
    let result = session
        .ok("check", json!({ "paths": ["."], "all": true }))
        .await;
    let all = findings(&result);
    assert!(
        all.iter()
            .any(|f| f.suppressed && f.locations[0].file == "src/b.jl"),
        "{all:?}"
    );
    // The suppressed finding is listed as a hint line, so the count names it among those
    // listed, never as one more on top of them.
    let summary = text(&result);
    assert!(summary.contains("hint: "), "{summary}");
    assert!(!summary.contains("more finding"), "{summary}");
    assert!(
        summary.contains("Also listed: 1 finding accepted by a deadhead-ignore directive"),
        "{summary}"
    );
}

// A percentile-only finding needs a ranked metric, so enough readings in the language.
#[tokio::test(flavor = "multi_thread")]
async fn check_with_all_adds_findings_ranked_by_percentile_alone() {
    let ranked = World::new(&[("src/d.jl", BRANCHY), ("src/pad.jl", &padding(20))]);
    let session = Session::start(&ranked).await;
    let shown = findings(&session.ok("check", json!({ "paths": ["."] })).await);
    assert!(
        shown.iter().all(deadhead_core::Finding::band_fired),
        "{shown:?}"
    );
    let all = findings(
        &session
            .ok("check", json!({ "paths": ["."], "all": true }))
            .await,
    );
    assert!(all.iter().any(|f| !f.band_fired()), "{all:?}");
}

// An agent reads the first finding first: the JSON and the lines both go most severe first,
// whatever file the findings sit in.
#[tokio::test(flavor = "multi_thread")]
async fn check_lists_the_most_severe_findings_first() {
    let world = World::new(&[
        (".deadhead.toml", "[bands]\nfunction_length = [5, 100]\n"),
        ("src/a.jl", BRANCHY),
        ("src/b.jl", EMPTY),
    ]);
    let session = Session::start(&world).await;
    let result = session.ok("check", json!({ "paths": ["."] })).await;
    let json = structured(&result);
    let bands: Vec<&str> = json["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["absolute"].as_str().unwrap())
        .collect();
    assert_eq!(bands.last(), Some(&"warn"), "{json}");
    assert!(bands.contains(&"high"), "{json}");
    assert!(descending(&bands, &["high", "warn"]), "{json}");
    let summary = text(&result);
    let severities: Vec<&str> = summary
        .lines()
        .filter_map(|l| l.split(": ").nth(1))
        .collect();
    assert!(descending(&severities, &["error", "warning"]), "{summary}");
}

/// Whether every entry of `seq` named in `order` comes no earlier in `order` than the one
/// before it.
fn descending(seq: &[&str], order: &[&str]) -> bool {
    let rank: Vec<usize> = seq
        .iter()
        .filter_map(|s| order.iter().position(|o| o == s))
        .collect();
    rank.windows(2).all(|w| w[0] <= w[1])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_list_is_cut_and_says_how_many_it_left_out() {
    let files: Vec<(String, &str)> = (0..300)
        .map(|i| (format!("src/f{i:03}.jl"), EMPTY))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let world = World::new(&files);
    let session = Session::start(&world).await;
    let result = session.ok("check", json!({ "paths": ["src"] })).await;
    let all = findings(&result);
    assert_eq!(all.iter().filter(|f| f.metric == "empty_body").count(), 300);
    let summary = text(&result);
    assert!(summary.len() < 12_000, "{}", summary.len());
    let shown = summary.lines().filter(|l| l.starts_with("src/f")).count();
    assert!(shown < all.len());
    let note = format!("{} more lines not shown", all.len() - shown);
    assert!(summary.contains(&note), "{summary}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_paths_list_is_named_in_part_and_counted() {
    let names: Vec<String> = (0..12).map(|i| format!("src/f{i:02}.jl")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|p| (p.as_str(), EMPTY)).collect();
    let world = World::new(&files);
    let session = Session::start(&world).await;
    let result = session.ok("check", json!({ "paths": names })).await;
    let summary = text(&result);
    let header = summary.lines().next().unwrap();
    assert!(
        header.contains(
            "under src/f00.jl, src/f01.jl, src/f02.jl, src/f03.jl, src/f04.jl and 7 more paths:"
        ),
        "{header}"
    );
    assert!(!header.contains("src/f05.jl"), "{header}");
    let few = session
        .ok("check", json!({ "paths": ["src/f00.jl", "src/f01.jl"] }))
        .await;
    let header = text(&few).lines().next().unwrap().to_owned();
    assert!(header.contains("under src/f00.jl, src/f01.jl:"), "{header}");
}

#[tokio::test(flavor = "multi_thread")]
async fn repeated_checks_reuse_digests_and_read_edits() {
    let world = World::new(&[("src/a.jl", EMPTY), ("src/b.jl", PLAIN)]);
    let session = Session::start(&world).await;
    session.ok("check", json!({ "paths": ["."] })).await;
    let cold = session.server.stats().await.unwrap();
    assert_eq!(cold.digests, 2);

    session.ok("check", json!({ "paths": ["."] })).await;
    let warm = session.server.stats().await.unwrap();
    assert_eq!((warm.digests, warm.scans), (2, cold.scans));

    world.write("src/b.jl", "function h()\nend\n");
    let edited = session.ok("check", json!({ "paths": ["."] })).await;
    assert!(has(&findings(&edited), "src/b.jl", "empty_body"));
    assert_eq!(session.server.stats().await.unwrap().digests, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_tool_refuses_an_argument_it_does_not_take() {
    let world = World::new(&[("src/a.jl", EMPTY)]);
    let session = Session::start(&world).await;
    let calls = [
        (
            "check",
            json!({ "paths": ["."], "bse": "main" }),
            "bse",
            "`paths`, `base`, `all`",
        ),
        (
            "explain",
            json!({ "finding": "src/a.jl:1:empty_body", "verbose": true }),
            "verbose",
            "`finding`",
        ),
        (
            "graph",
            json!({ "kind": "coupling", "granularty": "unit" }),
            "granularty",
            "`kind`, `paths`, `base`, `granularity`",
        ),
    ];
    for (tool, args, wrong, valid) in calls {
        let said = session.error(tool, args).await;
        assert!(said.contains(&format!("`{wrong}`")), "{tool}: {said}");
        assert!(said.contains(valid), "{tool}: {said}");
    }
    for tool in session.client.list_all_tools().await.unwrap() {
        assert_eq!(
            tool.input_schema.get("additionalProperties"),
            Some(&json!(false)),
            "{}",
            tool.name
        );
    }
    // The engine is left usable.
    session.ok("check", json!({ "paths": ["."] })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn check_refuses_paths_it_cannot_scope_to() {
    let world = World::new(&[("src/a.jl", EMPTY)]);
    let session = Session::start(&world).await;
    let missing = session
        .error("check", json!({ "paths": ["src/nope.jl"] }))
        .await;
    assert!(missing.contains("src/nope.jl"), "{missing}");
    let outside = session.error("check", json!({ "paths": [".."] })).await;
    assert!(outside.contains("outside"), "{outside}");
    let none = session.error("check", json!({ "paths": [] })).await;
    assert!(none.contains("\".\""), "{none}");
    let base = session
        .error("check", json!({ "paths": ["."], "base": "main" }))
        .await;
    // One prefix: the engine's error carries none of its own.
    assert_eq!(base, "deadhead: `base` needs a git repository");
    // The engine is left usable.
    session.ok("check", json!({ "paths": ["."] })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn check_against_a_base_reports_only_changed_lines() {
    let world = World::new(&[("src/a.jl", EMPTY), ("src/b.jl", PLAIN)]);
    world.commit(&["src"]);
    world.write("src/b.jl", &format!("{PLAIN}function h()\nend\n"));

    let session = Session::start(&world).await;
    let diff = session
        .ok("check", json!({ "paths": ["."], "base": "HEAD" }))
        .await;
    let diff = findings(&diff);
    assert!(!has(&diff, "src/a.jl", "empty_body"));
    assert!(has(&diff, "src/b.jl", "empty_body"));
    let whole = session.ok("check", json!({ "paths": ["."] })).await;
    assert!(has(&findings(&whole), "src/a.jl", "empty_body"));
    let unknown = session
        .error("check", json!({ "paths": ["."], "base": "no-such-ref" }))
        .await;
    assert_eq!(unknown, "deadhead: `base` ref not found: no-such-ref");
}

// Two new files an agent has not staged are the change: a duplicate between them is in
// scope under `base`, as the stop hook's `--since` ratchet already reports it.
#[tokio::test(flavor = "multi_thread")]
async fn check_against_a_base_reports_findings_in_untracked_files() {
    let world = World::new(&[("src/a.jl", PLAIN)]);
    world.commit(&["src"]);
    world.write("src/one.jl", BRANCHY);
    world.write("src/two.jl", BRANCHY);

    let session = Session::start(&world).await;
    let diff = session
        .ok("check", json!({ "paths": ["."], "base": "HEAD" }))
        .await;
    let diff = findings(&diff);
    assert!(has(&diff, "src/one.jl", "duplicate"), "{diff:?}");
    assert!(has(&diff, "src/two.jl", "duplicate"), "{diff:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn explain_reads_a_finding_with_its_metric_description() {
    let world = World::new(&[
        ("src/a.jl", EMPTY),
        ("src/c.jl", BRANCHY),
        ("src/d.jl", BRANCHY),
    ]);
    let session = Session::start(&world).await;
    let result = session
        .ok("explain", json!({ "finding": "src/a.jl:1:empty_body" }))
        .await;
    let out = text(&result);
    assert!(out.starts_with("src/a.jl:1:1: error: "), "{out}");
    assert!(out.contains("band: high"), "{out}");
    assert!(
        out.contains("percentile: none: a flag carries no rank"),
        "{out}"
    );
    assert!(
        out.contains("A definition whose body does nothing"),
        "{out}"
    );
    let structured = structured(&result);
    assert_eq!(structured["metric"], "empty_body");
    assert_eq!(
        structured["findings"][0]["locations"][0]["file"],
        "src/a.jl"
    );
    assert!(structured["description"].as_str().unwrap().contains("body"));

    let copy = session
        .ok("explain", json!({ "finding": "src/d.jl:1:duplicate" }))
        .await;
    let copy = text(&copy);
    assert!(
        copy.contains("src/c.jl:1") && copy.contains("src/d.jl:1"),
        "{copy}"
    );
    // A duplicate is a flag that carries its member count: its limits read as every
    // flag's do.
    assert!(
        copy.contains("limits: none, the metric is a flag: its presence is the finding"),
        "{copy}"
    );
    // Its value still reads with a meaning, taken from the metric's description.
    assert!(
        copy.contains("value: 2\nmeaning: 2 is the number of copies\n"),
        "{copy}"
    );
}

// A duplicate needs a directive at every copy: `explain` says so, and names the copy a
// partly accepted one still lacks a directive at.
#[tokio::test(flavor = "multi_thread")]
async fn explain_names_the_copy_a_partly_accepted_duplicate_lacks_a_directive_at() {
    let accepted = format!("# deadhead-ignore: duplicate\n{BRANCHY}");
    let world = World::new(&[("src/c.jl", accepted.as_str()), ("src/d.jl", BRANCHY)]);
    let session = Session::start(&world).await;
    let copy = session
        .ok("explain", json!({ "finding": "src/d.jl:1:duplicate" }))
        .await;
    let copy = text(&copy);
    assert!(
        copy.contains(
            "suppressed: no, accepted at 1 of 2 sites: add `deadhead-ignore: duplicate` at \
             src/d.jl:1 to accept it\n"
        ),
        "{copy}"
    );
    assert!(
        copy.contains(
            "only a directive at every one of its sites accepts a duplicate finding, so a \
             copy added later reports again\n"
        ),
        "{copy}"
    );
}

/// A root whose config sets `function_length` limits the branchy function passes, with an
/// empty body and enough readings to rank.
fn tight_length_world() -> World {
    World::new(&[
        (".deadhead.toml", "[bands]\nfunction_length = [5, 10]\n"),
        ("src/a.jl", EMPTY),
        ("src/d.jl", BRANCHY),
        ("src/pad.jl", &padding(20)),
    ])
}

// `explain` gives the limits the finding was judged against, as the resolved config sets
// them, and how far the value sits from them. It names no path into deadhead's source tree,
// which an agent working in another project cannot open: the description is the doc text.
#[tokio::test(flavor = "multi_thread")]
async fn explain_states_the_resolved_limits_and_no_source_tree_path() {
    let world = tight_length_world();
    let session = Session::start(&world).await;
    let result = session
        .ok(
            "explain",
            json!({ "finding": "src/d.jl:1:function_length" }),
        )
        .await;
    let out = text(&result);
    assert!(
        out.contains("limits: warn from 5, high from 10, both inclusive"),
        "{out}"
    );
    assert!(out.contains("16 is 6 past the high limit"), "{out}");
    assert!(
        out.contains(
            "percentile: 1.00 (p100), the fraction of this codebase's function_length \
             readings in the same language at or below this one"
        ),
        "{out}"
    );
    assert!(!out.contains("metrics.md"), "{out}");
    assert!(!out.contains("documented at"), "{out}");
    let structured = structured(&result);
    assert_eq!(structured["limits"], json!([5, 10]));
    assert!(structured.get("band").is_none(), "{structured}");
    assert!(structured.get("page").is_none(), "{structured}");
    assert_eq!(
        structured["directive"],
        json!("# deadhead-ignore: function_length")
    );
}

/// `name`, a function of eight lines in a TypeScript file.
fn eight_lines(name: &str) -> String {
    format!(
        "export function {name}(a: number, b: number) {{\n  const c = a + b;\n  const d = c * 2;\n  \
         const e = d - a;\n  const f = e + b;\n  const g = f * c;\n  return g;\n}}\n"
    )
}

// A `.tsx` unit is judged against its `[bands.tsx]` table, so `explain` states that table's
// limits for it and the corpus-wide ones for a `.ts` unit.
#[tokio::test(flavor = "multi_thread")]
async fn explain_states_the_limits_of_the_files_dialect() {
    let world = World::new(&[
        (
            ".deadhead.toml",
            "[bands]\nfunction_length = [2, 4]\n[bands.tsx]\nfunction_length = [3, 6]\n",
        ),
        ("src/logic.ts", &eight_lines("logic")),
        ("src/panel.tsx", &eight_lines("Panel")),
    ]);
    let session = Session::start(&world).await;
    let panel = session
        .ok(
            "explain",
            json!({ "finding": "src/panel.tsx:1:function_length" }),
        )
        .await;
    assert_eq!(structured(&panel)["limits"], json!([3, 6]));
    let out = text(&panel);
    assert!(out.contains("Panel: function_length 8 (high ≥ 6)"), "{out}");
    let logic = session
        .ok(
            "explain",
            json!({ "finding": "src/logic.ts:1:function_length" }),
        )
        .await;
    assert_eq!(structured(&logic)["limits"], json!([2, 4]));
    let out = text(&logic);
    assert!(out.contains("logic: function_length 8 (high ≥ 4)"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn explain_states_a_flag_has_no_limits_and_names_its_directive() {
    let world = tight_length_world();
    let session = Session::start(&world).await;
    let flag = session
        .ok("explain", json!({ "finding": "src/a.jl:1:empty_body" }))
        .await;
    let out = text(&flag);
    assert!(out.contains("limits: none, the metric is a flag"), "{out}");
    assert!(
        out.contains(
            "accept it with a directive a reviewer will see, such as \
             `# deadhead-ignore: empty_body` on its line or the line above"
        ),
        "{out}"
    );
    assert!(!out.contains("metrics.md"), "{out}");
}

// A reading with no percentile names the one reason that applies, from what the scan
// recorded: readings too few or so tied that a rank would say nothing, or a pass that
// scored fewer entries than it ranks at.
/// Twenty-one Julia parameter counts, twenty of them 0, two Python ones, and too few files
/// for the cohesion pass to rank.
fn unranked_world() -> World {
    let mut source = (1..=20).fold(String::new(), |mut out, i| {
        let _ = writeln!(out, "f{i}() = {i}");
        out
    });
    source.push_str("g(a, b, c) = a + b + c\n");
    World::new(&[
        (
            ".deadhead.toml",
            "[bands]\nparameter_count = [2, 3]\n[low_cohesion]\nmin_lines = 0\n",
        ),
        ("src/a.jl", &source),
        (
            "src/b.py",
            "def h(a, b, c):\n    return a + b + c\n\n\ndef k(a, b, c):\n    return a * b * c\n",
        ),
    ])
}

#[tokio::test(flavor = "multi_thread")]
async fn explain_names_why_a_reading_has_no_percentile() {
    let world = unranked_world();
    let session = Session::start(&world).await;
    let out = session.explained("src/b.py:1:parameter_count").await;
    assert!(
        out.contains(
            "percentile: none: this codebase has only 2 python parameter_count readings, under \
             the 20 a rank needs"
        ),
        "{out}"
    );

    let out = session.explained("src/a.jl:21:parameter_count").await;
    assert!(
        out.contains(
            "percentile: none: 20 of the 21 julia parameter_count readings are 0 or 1, so a \
             reading of 1 already ranks at p95, at or above the cut of p95"
        ),
        "{out}"
    );
    assert!(
        !out.contains("or most of its readings"),
        "names one cause: {out}"
    );

    let out = session.explained("src/a.jl:1:low_cohesion").await;
    assert!(
        out.contains(
            "percentile: none: the low_cohesion pass ranks a reading once it has scored 5 \
             files, and this codebase gave it fewer"
        ),
        "{out}"
    );
}

// Five one-parameter functions and twenty of two: a reading of 2 already reaches p95, and
// so do 21 of the 26 readings, so the cut leaves out under half of what it is set to.
#[tokio::test(flavor = "multi_thread")]
async fn explain_names_a_rank_most_readings_reach() {
    let mut source = (1..=5).fold(String::new(), |mut out, i| {
        let _ = writeln!(out, "f{i}(a) = a + {i}");
        out
    });
    for i in 1..=20 {
        let _ = writeln!(source, "g{i}(a, b) = a + b + {i}");
    }
    source.push_str("h(a, b, c) = a + b + c\n");
    let world = World::new(&[
        (
            ".deadhead.toml",
            "[bands]\nparameter_count = [2, 3]\n[low_cohesion]\nmin_lines = 0\n",
        ),
        ("src/a.jl", &source),
    ]);
    let session = Session::start(&world).await;
    let crowded = session
        .ok(
            "explain",
            json!({ "finding": "src/a.jl:26:parameter_count" }),
        )
        .await;
    let out = text(&crowded);
    assert!(
        out.contains(
            "percentile: none: 21 of the 26 julia parameter_count readings rank at or above \
             the cut of p95, so the cut leaves out 5 where it is set to leave out 25"
        ),
        "{out}"
    );
}

// Five unrelated one-liners: a file that splits into five components.
fn five_concerns() -> String {
    (1..=5).fold(String::new(), |mut out, i| {
        let _ = writeln!(out, "f{i}(a) = a + {i}");
        out
    })
}

// Five one-liners each calling the one before: a file of one component.
fn one_concern() -> String {
    (2..=5).fold("g1(a) = a\n".to_owned(), |mut out, i| {
        let _ = writeln!(out, "g{i}(a) = g{}(a)", i - 1);
        out
    })
}

// A corpus pass withholds its rank on the per-unit rule, and explain names that cause with
// the pass's own count rather than claiming it scored too few entries.
#[tokio::test(flavor = "multi_thread")]
async fn explain_names_why_a_corpus_pass_has_no_percentile() {
    const CONFIG: &str = "[bands]\nlow_cohesion = [5, 9]\n[low_cohesion]\nmin_lines = 0\n";
    let (split, joined) = (five_concerns(), one_concern());
    let mut files = vec![(".deadhead.toml".to_owned(), CONFIG.to_owned())];
    files.push(("src/a.jl".to_owned(), split.clone()));
    files.extend((0..20).map(|k| (format!("src/j{k:02}.jl"), joined.clone())));
    let pairs: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let world = World::new(&pairs);
    let tied = Session::start(&world).await;
    let out = text(
        &tied
            .ok("explain", json!({ "finding": "src/a.jl:1:low_cohesion" }))
            .await,
    );
    assert!(
        out.contains(
            "percentile: none: 20 of the 21 low_cohesion readings are 0 or 1, so a reading \
             of 1 already ranks at p95, at or above the cut of p95"
        ),
        "{out}"
    );

    let mut files = vec![(".deadhead.toml".to_owned(), CONFIG.to_owned())];
    files.push(("src/j.jl".to_owned(), joined));
    files.extend((0..5).map(|k| (format!("src/s{k}.jl"), split.clone())));
    let pairs: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let world = World::new(&pairs);
    let crowded = Session::start(&world).await;
    let out = text(
        &crowded
            .ok("explain", json!({ "finding": "src/s0.jl:1:low_cohesion" }))
            .await,
    );
    assert!(
        out.contains(
            "percentile: none: 5 of the 6 low_cohesion readings rank at or above the cut of \
             p95, so the cut leaves out 1 where it is set to leave out 6"
        ),
        "{out}"
    );
}

const DEEP: &str = "function deep(xs)
    for x in xs
        if x > 0
            while x > 1
                if x > 5
                    x -= 1
                end
                x -= 1
            end
        end
    end
    return xs
end
";

// The deepest line is read from the unit at explain time by the metric's own walk, so its
// depth is the reported reading.
#[tokio::test(flavor = "multi_thread")]
async fn explain_names_the_line_where_nesting_peaks() {
    let world = World::new(&[("src/deep.jl", DEEP)]);
    let session = Session::start(&world).await;
    let result = session
        .ok(
            "explain",
            json!({ "finding": "src/deep.jl:1:nesting_depth" }),
        )
        .await;
    let out = text(&result);
    assert!(out.contains("deepest nesting at line 5, depth 4"), "{out}");
    let structured = structured(&result);
    let evidence = &structured["evidence"][0];
    assert_eq!(evidence["unit"], "deep", "{structured}");
    assert_eq!(evidence["deepest"]["line"], 5, "{structured}");
    assert_eq!(
        evidence["deepest"]["depth"], structured["findings"][0]["value"],
        "{structured}"
    );
}

// Cognitive complexity is a sum, so its evidence is every line that added to it, costliest
// first, and the lines add up to the reading.
#[tokio::test(flavor = "multi_thread")]
async fn explain_lists_the_lines_that_cost_most_cognitive_complexity() {
    let world = World::new(&[
        (
            ".deadhead.toml",
            "[bands]\ncognitive_complexity = [5, 10]\n",
        ),
        ("src/a.jl", EMPTY),
        ("src/deep.jl", DEEP),
    ]);
    let session = Session::start(&world).await;
    let result = session
        .ok(
            "explain",
            json!({ "finding": "src/deep.jl:1:cognitive_complexity" }),
        )
        .await;
    let out = text(&result);
    assert!(
        out.contains("costliest lines: 5 (+4), 4 (+3), 3 (+2), 2 (+1)"),
        "{out}"
    );
    let json = structured(&result);
    let lines = json["evidence"][0]["costliest"].as_array().unwrap();
    assert_eq!(lines[0]["line"], 5, "{json}");
    let total: u64 = lines.iter().map(|l| l["cost"].as_u64().unwrap()).sum();
    assert_eq!(Some(total), json["findings"][0]["value"].as_u64(), "{json}");

    // A metric with no line reading carries no evidence field at all.
    let flag = session
        .ok("explain", json!({ "finding": "src/a.jl:1:empty_body" }))
        .await;
    assert!(
        structured(&flag).get("evidence").is_none(),
        "{}",
        text(&flag)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn explain_says_what_is_wrong_with_an_identifier() {
    let world = World::new(&[("src/a.jl", EMPTY)]);
    let session = Session::start(&world).await;
    let shape = session
        .error("explain", json!({ "finding": "empty_body" }))
        .await;
    assert!(shape.contains("path:line:metric"), "{shape}");
    let line = session
        .error("explain", json!({ "finding": "src/a.jl:x:empty_body" }))
        .await;
    assert!(line.contains("path:line:metric"), "{line}");
    let elsewhere = session
        .error("explain", json!({ "finding": "src/a.jl:7:empty_body" }))
        .await;
    assert!(elsewhere.contains("src/a.jl:1:empty_body"), "{elsewhere}");
    let unknown = session
        .error("explain", json!({ "finding": "src/z.jl:1:empty_body" }))
        .await;
    assert!(unknown.contains("check"), "{unknown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn graph_draws_a_view_over_the_root_or_some_paths() {
    let world = World::new(&[
        ("src/a.jl", EMPTY),
        ("lib/c.jl", BRANCHY),
        ("lib/d.jl", BRANCHY),
    ]);
    let session = Session::start(&world).await;
    let all = text(&session.ok("graph", json!({ "kind": "clones" })).await);
    assert!(all.starts_with("flowchart"), "{all}");
    assert!(all.contains("c.jl"), "{all}");
    let scoped = session
        .ok("graph", json!({ "kind": "clones", "paths": ["src"] }))
        .await;
    assert!(!text(&scoped).contains("c.jl"), "{}", text(&scoped));
    let unit = session
        .ok(
            "graph",
            json!({ "kind": "coupling", "granularity": "unit" }),
        )
        .await;
    assert!(text(&unit).starts_with("flowchart"));

    let kind = session.error("graph", json!({ "kind": "pie" })).await;
    assert!(kind.contains("coupling") && kind.contains("pie"), "{kind}");
    let change = session.error("graph", json!({ "kind": "change" })).await;
    assert!(change.contains("base"), "{change}");
    let grain = session
        .error(
            "graph",
            json!({ "kind": "coupling", "granularity": "atom" }),
        )
        .await;
    assert!(grain.contains("atom"), "{grain}");
    let missing = session
        .error("graph", json!({ "kind": "coupling", "paths": ["nope"] }))
        .await;
    assert!(missing.contains("nope"), "{missing}");
}

/// A git repository with one file the scan reads and one path for each reason it leaves a
/// path unread.
fn unread_world() -> World {
    let world = World::new(&[
        ("src/a.jl", PLAIN),
        ("vendor/sub/.git", "gitdir: ../../.git/modules/sub\n"),
        ("vendor/sub/b.jl", BRANCHY),
        ("test/t.jl", BRANCHY),
        (".hidden/c.jl", BRANCHY),
        ("notes.txt", "notes\n"),
        ("pkg/a_test.jl", BRANCHY),
        ("docs/guide.txt", "guide\n"),
        (".deadhead.toml", "ignore = [\"test/\", \"*_test.jl\"]\n"),
        (".gitignore", "build/\n"),
        ("build/out.jl", BRANCHY),
    ]);
    git2::Repository::init(world.root()).unwrap();
    world
}

/// Checks each `(path, note)` of `cases` alone, and asserts its summary carries the note.
async fn assert_check_notes(session: &Session, cases: &[(&str, &str)]) {
    for &(path, note) in cases {
        let result = session.ok("check", json!({ "paths": [path] })).await;
        let summary = text(&result);
        assert!(summary.contains(note), "{path}: {summary}");
    }
}

// A path the walk leaves out holds no finding because the scan never read it, so `check`
// says why rather than answering as it would for clean code.
#[tokio::test(flavor = "multi_thread")]
async fn check_names_a_path_the_scan_never_read_and_why() {
    let world = unread_world();
    let session = Session::start(&world).await;
    let cases = [
        (
            "build/out.jl",
            "`build/out.jl` holds no file the scan read: git ignores `build`",
        ),
        (
            "vendor/sub/b.jl",
            "`vendor/sub/b.jl` holds no file the scan read: it is inside `vendor/sub`, \
             another repository",
        ),
        (
            "test",
            "`test` holds no file the scan read: `ignore` matches `test`",
        ),
        (
            ".hidden/c.jl",
            "`.hidden/c.jl` holds no file the scan read: it is inside `.hidden`, a hidden \
             directory",
        ),
        (
            "notes.txt",
            "`notes.txt` holds no file the scan read: no language claims it",
        ),
        (
            "pkg",
            "`pkg` holds no file the scan read: the `ignore` patterns and `.gitignore` files left \
             nothing to read",
        ),
        (
            "docs",
            "`docs` holds no file the scan read: it holds no file a language claims",
        ),
    ];
    assert_check_notes(&session, &cases).await;
    let read = text(&session.ok("check", json!({ "paths": ["src"] })).await);
    assert!(!read.contains("holds no file"), "{read}");
}

// A named path the root's scan leaves out is not drawn: `graph` names it with its reason, as
// `check` does, and draws the paths the scan read.
#[tokio::test(flavor = "multi_thread")]
async fn graph_draws_only_files_the_scan_read() {
    let world = World::new(&[
        ("src/a.jl", BRANCHY),
        ("src/c.jl", BRANCHY),
        ("vendor/sub/.git", "gitdir: ../../.git/modules/sub\n"),
        ("vendor/sub/d.jl", BRANCHY),
        ("test/t.jl", BRANCHY),
        (".deadhead.toml", "ignore = [\"test/\"]\n"),
    ]);
    let session = Session::start(&world).await;
    let ignored = text(
        &session
            .ok("graph", json!({ "kind": "clones", "paths": ["test"] }))
            .await,
    );
    assert!(
        ignored.starts_with("`test` holds no file the scan read: `ignore` matches `test`"),
        "{ignored}"
    );
    let sub = text(
        &session
            .ok(
                "graph",
                json!({ "kind": "clones", "paths": ["vendor/sub"] }),
            )
            .await,
    );
    assert!(
        sub.starts_with("`vendor/sub` holds no file the scan read"),
        "{sub}"
    );
    let both = session
        .ok(
            "graph",
            json!({ "kind": "clones", "paths": ["src", "vendor/sub"] }),
        )
        .await;
    let drawn = text(&both);
    assert!(drawn.starts_with("flowchart"), "{drawn}");
    assert!(drawn.contains("a.jl") && !drawn.contains("d.jl"), "{drawn}");
    let note = &both.content[1].as_text().unwrap().text;
    assert!(note.starts_with("`vendor/sub` holds no file"), "{note}");
}

/// A root whose `src/a.jl` reads a definition from a file the root's `ignore` leaves out and
/// one from a file the root's `.gitattributes` marks generated, both under `src`.
fn root_left_out_world() -> World {
    World::new(&[
        (
            "src/mod.jl",
            "include(\"a.jl\")\ninclude(\"gen/g.jl\")\ninclude(\"parser.jl\")\n",
        ),
        ("src/a.jl", "export entry\nentry() = shared() + parsed()\n"),
        ("src/gen/g.jl", "export shared\nshared() = 1\n"),
        ("src/parser.jl", "export parsed\nparsed() = 2\n"),
        (".deadhead.toml", "ignore = [\"src/gen/\"]\n"),
        (".gitattributes", "src/parser.jl linguist-generated\n"),
    ])
}

// A named path is read as the root's scan reads it, so the root's `ignore` patterns and
// `.gitattributes` leave the same files out of `graph` as out of `check`.
#[tokio::test(flavor = "multi_thread")]
async fn graph_on_a_named_path_leaves_out_what_the_root_leaves_out() {
    let world = root_left_out_world();
    let session = Session::start(&world).await;
    let drawn = text(
        &session
            .ok(
                "graph",
                json!({ "kind": "coupling", "granularity": "file", "paths": ["src"] }),
            )
            .await,
    );
    assert!(drawn.contains("a.jl"), "{drawn}");
    assert!(!drawn.contains("g.jl"), "{drawn}");
    assert!(!drawn.contains("parser.jl"), "{drawn}");
}

// The change view reads the base revision as the root's scan would, so a file the root leaves
// out at both revisions is not drawn as deleted, and an edge the base already held is drawn
// as grown.
#[tokio::test(flavor = "multi_thread")]
async fn graph_change_on_a_named_path_leaves_out_what_the_root_leaves_out_at_the_base() {
    let world = root_left_out_world();
    world.write(
        "src/mod.jl",
        "include(\"a.jl\")\ninclude(\"b.jl\")\ninclude(\"gen/g.jl\")\ninclude(\"parser.jl\")\n",
    );
    world.write("src/b.jl", "export kept, other\nkept() = 3\nother() = 4\n");
    world.write(
        "src/a.jl",
        "export entry\nentry() = shared() + parsed() + kept()\n",
    );
    world.commit(&["*"]);
    world.write(
        "src/a.jl",
        "export entry\nentry() = shared() + parsed() + kept() + other()\n",
    );
    let session = Session::start(&world).await;
    let drawn = text(
        &session
            .ok(
                "graph",
                json!({ "kind": "change", "base": "HEAD", "paths": ["src"] }),
            )
            .await,
    );
    assert!(drawn.contains("a_jl ==>|+1 other| b_jl"), "{drawn}");
    assert!(!drawn.contains("g.jl"), "{drawn}");
    assert!(!drawn.contains("parser.jl"), "{drawn}");
}

// A generated file is left out of the scan and listed, named relative to the root like a
// finding, and only under the paths the call asked about.
#[tokio::test(flavor = "multi_thread")]
async fn a_generated_file_is_listed_as_skipped() {
    let world = World::new(&[
        ("src/a.jl", PLAIN),
        (
            "src/gen.jl",
            "# Code generated by a tool. DO NOT EDIT.\nh(x) = x\n",
        ),
        ("other/gen.jl", "# @generated\nh(x) = x\n"),
    ]);
    let session = Session::start(&world).await;
    let result = session.ok("check", json!({ "paths": ["src"] })).await;
    let expected = SkippedFile {
        path: PathBuf::from("src/gen.jl"),
        reason: SkipReason::GeneratedMarker { line: 1 },
    };
    assert_eq!(findings(&result).skipped_files(), [expected]);
    let summary = text(&result);
    assert!(
        summary.contains("src/gen.jl: generated, marked on line 1"),
        "{summary}"
    );
    assert!(!summary.contains("other/gen.jl"), "{summary}");
}

/// Checks `src` of a root whose `src/.gitattributes` holds `attributes`, and asserts the scan
/// skipped `file` alone, for the reason `reason` gives with the attributes file, and the
/// summary says `said`.
async fn assert_skipped_by_attributes(
    file: &str,
    attributes: &str,
    reason: fn(PathBuf) -> SkipReason,
    said: &str,
) {
    let world = World::new(&[
        ("src/a.jl", PLAIN),
        (file, "h(x) = x\n"),
        ("src/.gitattributes", attributes),
    ]);
    let session = Session::start(&world).await;
    let result = session.ok("check", json!({ "paths": ["src"] })).await;
    let expected = SkippedFile {
        path: PathBuf::from(file),
        reason: reason(PathBuf::from("src/.gitattributes")),
    };
    assert_eq!(findings(&result).skipped_files(), [expected]);
    let summary = text(&result);
    assert!(summary.contains(said), "{summary}");
}

// The `.gitattributes` that marks a file generated is named relative to the root, as the
// file itself is.
#[tokio::test(flavor = "multi_thread")]
async fn a_linguist_generated_files_attributes_are_named_relative_to_the_root() {
    assert_skipped_by_attributes(
        "src/gen.jl",
        "gen.jl linguist-generated\n",
        |attributes| SkipReason::LinguistGenerated { attributes },
        "src/gen.jl: generated, marked `linguist-generated` in src/.gitattributes",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linguist_vendored_files_attributes_are_named_relative_to_the_root() {
    assert_skipped_by_attributes(
        "src/vendor/lib.jl",
        "vendor/** linguist-vendored\n",
        |attributes| SkipReason::LinguistVendored { attributes },
        "src/vendor/lib.jl: vendored, marked `linguist-vendored` in src/.gitattributes",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_untrusted_repo_script_is_skipped_and_reported_until_trusted() {
    let world = World::new(&[
        ("src/a.jl", "# TODO: later\nfunction g(x)\n    x + 1\nend\n"),
        ("lint/todo.lua", TODO_LUA),
        (
            ".deadhead.toml",
            "[scripts.todo]\nscript = \"lint/todo.lua\"\ndescription = \"A TODO left in.\"\n",
        ),
    ]);
    let session = Session::start(&world).await;
    let skipped = session.ok("check", json!({ "paths": ["."] })).await;
    assert_eq!(findings(&skipped).skipped_scripts().len(), 1);
    let summary = text(&skipped);
    assert!(summary.contains("script rule(s) skipped"), "{summary}");
    assert!(summary.contains("deadhead trust"), "{summary}");

    let config = deadhead_core::Config::load(&[world.root().join(".deadhead.toml")])
        .unwrap()
        .config;
    let store_path = world.root().join("trust.toml");
    let mut store = deadhead_lua::TrustStore::load(&store_path).unwrap();
    store.trust(config.scripts()).unwrap();
    store.save(&store_path).unwrap();
    let trusted = session.ok("check", json!({ "paths": ["."] })).await;
    let trusted = findings(&trusted);
    assert_eq!(trusted.skipped_scripts(), []);
    assert!(has(&trusted, "src/a.jl", "todo"));
    let explained = session
        .ok("explain", json!({ "finding": "src/a.jl:1:todo" }))
        .await;
    assert!(text(&explained).contains("A TODO left in."));
}

#[tokio::test(flavor = "multi_thread")]
async fn trust_repo_runs_repo_scripts_and_says_so() {
    let world = World::new(&[
        ("src/a.jl", "# TODO: later\nfunction g(x)\n    x + 1\nend\n"),
        ("lint/todo.lua", TODO_LUA),
        (
            ".deadhead.toml",
            "[scripts.todo]\nscript = \"lint/todo.lua\"\n",
        ),
    ]);
    let env = Environment {
        opt_in: Some("--trust-repo".to_owned()),
        ..world.env()
    };
    let session = Session::start_in(&world.root(), env).await;
    let result = session.ok("check", json!({ "paths": ["."] })).await;
    assert!(has(&findings(&result), "src/a.jl", "todo"));
    assert!(text(&result).contains("--trust-repo"), "{}", text(&result));
}

// The flags bundled with deadhead as Lua scripts run behind `check`, as a CLI scan runs them.
#[tokio::test(flavor = "multi_thread")]
async fn check_reports_the_flags_bundled_as_lua_scripts() {
    let source = "function h(x, spare)\n    try\n        x + 1\n    catch\n    end\nend\n";
    let world = World::new(&[("src/a.jl", source)]);
    let session = Session::start(&world).await;
    let all = findings(&session.ok("check", json!({ "paths": ["."] })).await);
    let flag = deadhead_core::RuleKind::Flag {
        severity: deadhead_core::Band::High,
    };
    for metric in ["empty_catch", "unused_parameter"] {
        let bundled =
            deadhead_core::ScriptHost::bundled(deadhead_lua::LuaHost::builtin(), metric, flag);
        assert!(bundled.is_ok(), "{metric} is bundled as a script");
        assert!(has(&all, "src/a.jl", metric), "{metric}");
    }
}

/// `#in_call? @node`: some strict ancestor of the node has the given kind.
const IN_CALL_LUA: &str = r"
local M = { layout = 3 }
function M.test(t, n, kind)
  local p = t:parent(n)
  while p ~= nil do
    if t:kind(p) == kind then return true end
    p = t:parent(p)
  end
  return false
end
return M
";

// A pattern rule calling a Lua predicate runs behind `check` once the repository's scripts
// may run.
#[tokio::test(flavor = "multi_thread")]
async fn check_runs_lua_predicates_in_pattern_rules() {
    let world = World::new(&[
        ("src/a.jl", "x = 1\nh(x)\n"),
        ("lint/in_call.lua", IN_CALL_LUA),
        (
            ".deadhead/patterns/julia.patterns.scm",
            "((identifier) @arg_name (#in_call? @arg_name \"call_expression\"))\n",
        ),
        (
            ".deadhead.toml",
            "[patterns.arg_name]\nmessage = \"an identifier inside a call\"\n\
             [scripts.in_call]\nscript = \"lint/in_call.lua\"\nstage = \"predicate\"\n",
        ),
    ]);
    let env = Environment {
        opt_in: Some("--trust-repo".to_owned()),
        ..world.env()
    };
    let session = Session::start_in(&world.root(), env).await;
    let all = findings(&session.ok("check", json!({ "paths": ["."] })).await);
    let lines: Vec<usize> = all
        .iter()
        .filter(|f| f.metric == "arg_name")
        .map(|f| f.locations[0].line)
        .collect();
    assert_eq!(lines, [2, 2], "{all:?}");
}
