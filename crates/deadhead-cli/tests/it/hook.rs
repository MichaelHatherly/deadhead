//! `deadhead hook claude-code`: the hooks the Claude Code plugin runs, fed the JSON Claude Code
//! writes to a hook's stdin, read from `tests/fixtures/hook` with the paths filled in.

use crate::support;
use crate::support::repo;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use repo::{commit_all, gitrepo};
use serde_json::Value;
use support::{Cli, deepfn, modsrc};

/// The fixture `name` with `$ROOT` and `$FILE` replaced by `root` and `file`.
fn payload(name: &str, root: &Path, file: &Path) -> String {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hook");
    let text = fs::read_to_string(fixture.join(name)).unwrap();
    let quoted = |p: &Path| serde_json::to_string(p.to_str().unwrap()).unwrap();
    text.replace("\"$ROOT\"", &quoted(root))
        .replace("\"$FILE\"", &quoted(file))
}

/// The Claude Code hook for `event` run on the JSON `payload`.
fn run_hook(cli: &Cli, event: &str, payload: &str) -> Output {
    cli.run_stdin(&["hook", "claude-code", event], payload)
}

fn post_tool_use(cli: &Cli, fixture: &str, root: &Path, file: &Path) -> Output {
    run_hook(cli, "post-tool-use", &payload(fixture, root, file))
}

fn stop(cli: &Cli, fixture: &str, root: &Path) -> Output {
    run_hook(cli, "stop", &payload(fixture, root, root))
}

/// The hook's stdout as JSON, after checking it exited 0.
fn reply(out: &Output) -> Value {
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The context a `PostToolUse` reply adds, after checking the reply's shape.
fn context(out: &Output) -> String {
    let reply = reply(out);
    let specific = &reply["hookSpecificOutput"];
    assert_eq!(specific["hookEventName"], "PostToolUse", "{reply}");
    specific["additionalContext"].as_str().unwrap().to_owned()
}

fn silent(out: &Output) {
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

/// A repository holding `src/deep.jl`, whose function nests past the high band, and
/// `src/flat.jl`, which trips nothing.
fn two_files() -> (tempfile::TempDir, std::path::PathBuf) {
    let (guard, root, src) = gitrepo();
    fs::write(src.join("deep.jl"), modsrc(&["deep(1)"], &deepfn("deep"))).unwrap();
    fs::write(
        src.join("flat.jl"),
        modsrc(&["flat(1)"], "flat(x) = x + 1\n"),
    )
    .unwrap();
    (guard, root)
}

#[test]
fn post_tool_use_reports_the_edited_files_findings_as_context() {
    let cli = Cli::new();
    let (_guard, root) = two_files();
    let file = root.join("src/deep.jl");
    let said = context(&post_tool_use(
        &cli,
        "post-tool-use-edit.json",
        &root,
        &file,
    ));
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(
        lines[0],
        "deadhead: 2 findings in src/deep.jl after this edit (the first report on it this \
         session, so none is marked new):",
        "{said}"
    );
    assert_eq!(
        lines[1],
        "src/deep.jl:4:1: error: deep: nesting_depth 6 (high ≥ 6) [nesting_depth]"
    );
    assert!(
        lines[2].starts_with("src/deep.jl:4:1: warning: deep: cognitive_complexity"),
        "errors come first: {said}"
    );
    assert_eq!(lines.len(), 3, "only the edited file's findings: {said}");
}

#[test]
fn post_tool_use_says_so_when_the_edited_file_is_clean() {
    let cli = Cli::new();
    let (_guard, root) = two_files();
    let file = root.join("src/flat.jl");
    let said = context(&post_tool_use(
        &cli,
        "post-tool-use-write.json",
        &root,
        &file,
    ));
    assert_eq!(
        said,
        "deadhead: no findings in src/flat.jl after this edit."
    );
}

#[test]
fn post_tool_use_leaves_a_file_no_language_claims_alone() {
    let cli = Cli::new();
    let (_guard, root) = two_files();
    let file = root.join("README.md");
    fs::write(&file, "# notes\n").unwrap();
    silent(&post_tool_use(
        &cli,
        "post-tool-use-write.json",
        &root,
        &file,
    ));
}

#[test]
fn post_tool_use_scans_a_directory_outside_any_repository() {
    let cli = Cli::new();
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("deep.jl");
    fs::write(&file, modsrc(&["deep(1)"], &deepfn("deep"))).unwrap();
    let said = context(&post_tool_use(
        &cli,
        "post-tool-use-edit.json",
        dir.path(),
        &file,
    ));
    assert!(
        said.starts_with("deadhead: 2 findings in deep.jl"),
        "{said}"
    );
}

#[test]
fn post_tool_use_ignores_a_payload_naming_no_file() {
    let cli = Cli::new();
    let payload = r#"{"hook_event_name":"PostToolUse","tool_name":"Edit","tool_input":{}}"#;
    silent(&run_hook(&cli, "post-tool-use", payload));
}

#[test]
fn post_tool_use_rejects_input_that_is_not_json() {
    let cli = Cli::new();
    let out = run_hook(&cli, "post-tool-use", "not json");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("hook input"), "{stderr}");
}

/// `src/util.ts` holding `body` in a fresh repository.
fn ts_util(body: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let (guard, root, src) = gitrepo();
    let file = src.join("util.ts");
    fs::write(&file, body).unwrap();
    (guard, root, file)
}

const DOUBLE: &str = "export function double(x: number, label: string): number {
  const scratch = 1;
  return x * 2;
}
";

/// The post-edit context for `file` in session `session`.
fn edited(cli: &Cli, root: &Path, file: &Path, session: &str) -> String {
    let payload = payload("post-tool-use-edit.json", root, file)
        .replace("5f0c2a9e-1b7d-4c3e-9a51-0e6f8d2b4c71", session);
    context(&run_hook(cli, "post-tool-use", &payload))
}

// An edit that removes findings says which, so a fix is confirmed by name rather than by a
// line missing from a list the agent has to diff against the last one.
#[test]
fn post_tool_use_names_what_an_edit_cleared() {
    let cli = Cli::new();
    let (_guard, root, file) = ts_util(DOUBLE);
    let first = edited(&cli, &root, &file, "s1");
    assert!(!first.contains("cleared"), "{first}");
    assert!(first.contains("[unused_parameter]"), "{first}");

    fs::write(
        &file,
        "export function double(x: number): number {\n  return x * 2;\n}\n",
    )
    .unwrap();
    let said = edited(&cli, &root, &file, "s1");
    let cleared: Vec<&str> = said
        .lines()
        .filter_map(|l| l.strip_prefix("deadhead: cleared: "))
        .collect();
    assert_eq!(
        cleared,
        [
            "double: unused_parameter label (high)",
            "double: unused_local scratch (high)"
        ],
        "{said}"
    );

    let again = edited(&cli, &root, &file, "s1");
    assert!(!again.contains("cleared"), "reported once: {again}");
}

// An edit's findings come first, marked `new:`, so the agent sees what it caused without
// diffing against the last list. The first report on a file has nothing to compare
// against, so it marks nothing and says why.
#[test]
fn post_tool_use_marks_what_an_edit_introduced() {
    let cli = Cli::new();
    let (_guard, root, file) = ts_util(DOUBLE);
    let first = edited(&cli, &root, &file, "s1");
    let head = first.lines().next().unwrap();
    assert_eq!(
        head,
        "deadhead: 2 findings in src/util.ts after this edit (the first report on it this \
         session, so none is marked new):",
        "{first}"
    );
    assert!(!first.contains("new: "), "{first}");

    fs::write(
        &file,
        DOUBLE.replace("label: string", "label: string, extra: number"),
    )
    .unwrap();
    let said = edited(&cli, &root, &file, "s1");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(
        lines[0], "deadhead: 3 findings in src/util.ts after this edit, 1 new:",
        "{said}"
    );
    assert!(
        lines[1].starts_with("new: src/util.ts:1:")
            && lines[1].contains("double: unused_parameter extra (high)"),
        "the new finding leads: {said}"
    );
    assert_eq!(said.matches("new: ").count(), 1, "{said}");

    let again = edited(&cli, &root, &file, "s1");
    assert!(
        again.starts_with("deadhead: 3 findings in src/util.ts after this edit, none new:"),
        "{again}"
    );
}

// The state is the session's own: another session's first report on the file clears
// nothing.
#[test]
fn post_tool_use_keeps_what_it_reported_per_session() {
    let cli = Cli::new();
    let (_guard, root, file) = ts_util(DOUBLE);
    edited(&cli, &root, &file, "s1");
    fs::write(
        &file,
        "export function double(x: number): number {\n  return x * 2;\n}\n",
    )
    .unwrap();
    let said = edited(&cli, &root, &file, "s2");
    assert!(!said.contains("cleared"), "{said}");
}

// A directive that worked names the finding it accepted the first time, so the agent sees
// it hit the one intended, then only counts it. One naming no metric warns, so a typo and
// an accepted finding never look alike.
#[test]
fn post_tool_use_names_a_newly_suppressed_finding_then_counts_it() {
    let cli = Cli::new();
    let accepted = DOUBLE.replace(
        "  const scratch",
        "  // deadhead-ignore: unused_local\n  const scratch",
    );
    let (_guard, root, file) = ts_util(&accepted);
    let said = edited(&cli, &root, &file, "s1");
    let suppressed: Vec<&str> = said.lines().filter(|l| l.contains("suppressed")).collect();
    assert_eq!(
        suppressed,
        ["deadhead: suppressed: double: unused_local scratch (high)"],
        "{said}"
    );
    assert!(!said.contains("[unused_local]"), "{said}");

    let said = edited(&cli, &root, &file, "s1");
    let suppressed: Vec<&str> = said.lines().filter(|l| l.contains("suppressed")).collect();
    assert_eq!(
        suppressed,
        ["deadhead: 1 suppressed by deadhead-ignore in src/util.ts."],
        "{said}"
    );
    assert!(!said.contains("cleared"), "{said}");

    fs::write(&file, accepted.replace("unused_local", "unused_locl")).unwrap();
    let said = edited(&cli, &root, &file, "s1");
    assert!(said.contains("[unused_local]"), "{said}");
    assert!(
        said.lines().any(|l| l
            == "deadhead: warning: src/util.ts:2: unknown metric `unused_locl` in suppression directive"),
        "{said}"
    );
}

/// Backdates `dir`'s modification time.
fn set_dir_modified(dir: &Path, time: std::time::SystemTime) {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // Windows opens a directory only with backup semantics, and sets its times only with
    // write-attributes access.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0200_0000).access_mode(0x0100);
    }
    options.open(dir).unwrap().set_modified(time).unwrap();
}

// A session nobody has touched for a week is swept, so state never piles up.
#[test]
fn post_tool_use_sweeps_stale_sessions() {
    let cli = Cli::new();
    let (_guard, root, file) = ts_util(DOUBLE);
    edited(&cli, &root, &file, "old");
    let sessions = cli.cache_dir().join("hooks/claude-code");
    let old = sessions.join("old");
    assert!(old.is_dir());
    let stale = std::time::SystemTime::now() - std::time::Duration::from_hours(8 * 24);
    set_dir_modified(&old, stale);
    edited(&cli, &root, &file, "new");
    assert!(!old.exists());
    assert!(sessions.join("new").is_dir());
}

/// A repository whose `src/a.jl` and `src/b.jl` the hook sees edited in one session.
struct Twins {
    _guard: tempfile::TempDir,
    root: PathBuf,
    a: PathBuf,
    b: PathBuf,
}

impl Twins {
    /// `src/a.jl` holding a function, then `src/b.jl` a copy of it, each edit reported in
    /// turn, with the context the copy's edit reported.
    fn copied(cli: &Cli) -> (Self, String) {
        let (guard, root, src) = gitrepo();
        let twins = Twins {
            _guard: guard,
            root,
            a: src.join("a.jl"),
            b: src.join("b.jl"),
        };
        let said = twins.write(cli, &twins.a, &deepfn("twin"));
        assert!(!said.contains("[duplicate]"), "{said}");
        let said = twins.write(cli, &twins.b, &deepfn("twin"));
        (twins, said)
    }

    /// Writes `text` to `file` and returns the context the hook reports on the edit.
    fn write(&self, cli: &Cli, file: &Path, text: &str) -> String {
        fs::write(file, text).unwrap();
        edited(cli, &self.root, file, "s1")
    }
}

/// Whether `text` holds an error line for a duplicate at line 1 of `path`.
fn has_duplicate_at(text: &str, path: &str) -> bool {
    text.lines()
        .any(|l| l.starts_with(&format!("{path}:1:1: error: ")) && l.ends_with("[duplicate]"))
}

// A finding with a site in the edited file and one elsewhere, a duplicate's other copy, is
// reported for the other file too.
#[test]
fn post_tool_use_reports_findings_shared_with_other_files() {
    let cli = Cli::new();
    let (_twins, said) = Twins::copied(&cli);
    let (own, shared) = said
        .split_once("deadhead: findings in other files that share a site with src/b.jl:")
        .unwrap_or_else(|| panic!("{said}"));
    assert!(has_duplicate_at(own, "src/b.jl"), "{said}");
    assert!(has_duplicate_at(shared, "src/a.jl"), "{said}");
    assert!(
        !shared.contains("[nesting_depth]"),
        "only what b shares: {said}"
    );
}

// Both sides clear: the edited file's, and the other file's, which the agent was told
// about when the copy appeared.
#[test]
fn post_tool_use_clears_a_shared_finding_on_both_files() {
    let cli = Cli::new();
    let (twins, _) = Twins::copied(&cli);
    let said = twins.write(&cli, &twins.b, "flat(x) = x + 1\n");
    let cleared: Vec<&str> = said
        .lines()
        .filter(|l| l.starts_with("deadhead: cleared") && l.contains("duplicated"))
        .collect();
    assert_eq!(
        cleared,
        [
            "deadhead: cleared: twin: duplicated in 2 places (high), copies in the same \
             directory; also at src/a.jl twin",
            "deadhead: cleared in src/a.jl: twin: duplicated in 2 places (high), copies in the \
             same directory; also at src/b.jl twin"
        ],
        "{said}"
    );
}

// The copy comes back after a fix, and the next fix lands in the other file.
#[test]
fn post_tool_use_clears_a_shared_finding_fixed_in_the_other_file() {
    let cli = Cli::new();
    let (twins, _) = Twins::copied(&cli);
    twins.write(&cli, &twins.b, "flat(x) = x + 1\n");
    twins.write(&cli, &twins.b, &deepfn("twin"));
    let said = twins.write(&cli, &twins.a, "other(x) = x - 1\n");
    let cleared: Vec<&str> = said
        .lines()
        .filter(|l| l.starts_with("deadhead: cleared") && l.contains("duplicated"))
        .collect();
    assert_eq!(cleared.len(), 2, "{said}");
    assert!(
        cleared[0].starts_with("deadhead: cleared: twin: duplicated in 2 places")
            && cleared[0].ends_with("also at src/b.jl twin"),
        "{said}"
    );
    assert!(
        cleared[1].starts_with("deadhead: cleared in src/b.jl: twin: duplicated in 2 places")
            && cleared[1].ends_with("also at src/a.jl twin"),
        "{said}"
    );
    let said = edited(&cli, &twins.root, &twins.b, "s1");
    assert!(!said.contains("duplicated"), "reported once: {said}");
}

#[test]
fn stop_blocks_once_on_a_finding_the_working_tree_adds() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("m.jl"), modsrc(&["big(0)"], &deepfn("big"))).unwrap();
    commit_all(&root, "already over band");
    silent(&stop(&cli, "stop.json", &root));

    let both = deepfn("big") + &deepfn("wide");
    fs::write(src.join("m.jl"), modsrc(&["big(0)", "wide(0)"], &both)).unwrap();
    let reply = reply(&stop(&cli, "stop.json", &root));
    assert_eq!(reply["decision"], "block", "{reply}");
    let reason = reply["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("deadhead: the working tree adds"),
        "{reason}"
    );
    assert!(
        reason.contains("wide: nesting_depth 6 (high ≥ 6)"),
        "{reason}"
    );
    assert!(!reason.contains("big: nesting_depth"), "{reason}");
    assert!(
        reason.contains("such as `# deadhead-ignore: duplicate` on its line or the line above"),
        "{reason}"
    );

    silent(&stop(&cli, "stop-active.json", &root));
}

// Findings in files with different comment syntax get one example each, naming a file it
// applies to, so a copied example is never a syntax error.
#[test]
fn stop_gives_an_example_per_comment_syntax() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("m.jl"), modsrc(&["m(0)"], "m(x) = x\n")).unwrap();
    commit_all(&root, "init");
    fs::write(src.join("m.jl"), modsrc(&["deep(0)"], &deepfn("deep"))).unwrap();
    let mut js = "return x;".to_owned();
    for i in (1..=6).rev() {
        js = format!("if (x > {i}) {{\n{js}\n}}");
    }
    fs::write(
        src.join("w.js"),
        format!("export function wide(x) {{\n{js}\n}}\n"),
    )
    .unwrap();

    let reply = reply(&stop(&cli, "stop.json", &root));
    let reason = reply["reason"].as_str().unwrap();
    assert!(
        reason.contains(
            "such as `# deadhead-ignore: nesting_depth` in src/m.jl or \
             `// deadhead-ignore: nesting_depth` in src/w.js, on its line or the line above"
        ),
        "{reason}"
    );
}

// A duplicate is one finding with a line at each copy, as the language server publishes
// it, so the reason counts the problems and, apart, the sites it lists.
#[test]
fn stop_counts_problems_and_the_sites_it_lists() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("m.jl"), modsrc(&["m(0)"], "m(x) = x\n")).unwrap();
    commit_all(&root, "init");
    fs::write(src.join("a.jl"), deepfn("twin")).unwrap();
    fs::write(src.join("b.jl"), deepfn("twin")).unwrap();

    let reply = reply(&stop(&cli, "stop.json", &root));
    let reason = reply["reason"].as_str().unwrap();
    let mut lines = reason.lines();
    let head = lines.next().unwrap();
    let listed: Vec<&str> = lines.filter(|l| l.starts_with("src/")).collect();
    assert!(
        listed.iter().filter(|l| l.contains("[duplicate]")).count() == 2,
        "{reason}"
    );
    let problems = listed.len() - 1;
    assert!(
        head.contains(&format!(
            "adds {problems} errors at {} sites that HEAD",
            listed.len()
        )),
        "{reason}"
    );
}

// One directive accepts only the copy it sits at, so the reason says a duplicate needs one
// at every copy and names the copy still without one.
#[test]
fn stop_names_the_copy_a_partly_accepted_duplicate_lacks_a_directive_at() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("m.jl"), modsrc(&["m(0)"], "m(x) = x\n")).unwrap();
    commit_all(&root, "init");
    let twin = deepfn("twin");
    fs::write(
        src.join("a.jl"),
        format!("# deadhead-ignore: duplicate\n{twin}"),
    )
    .unwrap();
    fs::write(src.join("b.jl"), &twin).unwrap();

    let reply = reply(&stop(&cli, "stop.json", &root));
    let reason = reply["reason"].as_str().unwrap();
    assert!(
        reason.contains(
            "deadhead: only a directive at every one of its sites accepts a duplicate finding, \
             so a copy added later reports again."
        ),
        "{reason}"
    );
    assert!(
        reason.contains(
            "deadhead: duplicate at src/a.jl:2 is accepted at 1 of 2 sites: add \
             `deadhead-ignore: duplicate` at src/b.jl:1 to accept it."
        ),
        "{reason}"
    );
}

#[test]
fn stop_lets_a_directory_outside_any_repository_finish() {
    let cli = Cli::new();
    let dir = tempfile::TempDir::new().unwrap();
    fs::write(
        dir.path().join("m.jl"),
        modsrc(&["deep(1)"], &deepfn("deep")),
    )
    .unwrap();
    silent(&stop(&cli, "stop.json", dir.path()));
}

#[test]
fn post_tool_use_fits_many_findings_under_the_context_cap() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    let names: Vec<String> = (0..60).map(|i| format!("deep{i}")).collect();
    let calls: Vec<String> = names.iter().map(|n| format!("{n}(1)")).collect();
    let calls: Vec<&str> = calls.iter().map(String::as_str).collect();
    let defs: String = names.iter().map(|n| deepfn(n)).collect();
    let file = src.join("many.jl");
    fs::write(&file, modsrc(&calls, &defs)).unwrap();
    let said = context(&post_tool_use(
        &cli,
        "post-tool-use-edit.json",
        &root,
        &file,
    ));
    assert!(said.len() <= 10_000, "{} characters", said.len());
    let last = said.lines().last().unwrap();
    assert!(
        last.starts_with("deadhead: ") && last.contains("more not shown"),
        "{last}"
    );
    assert!(said.contains(": error: "), "errors come first: {said}");
}

/// Each command the plugin in `editors/claude-code` runs, as the arguments after the
/// binary, with that binary named by `DEADHEAD_BIN` or found on `PATH`.
fn plugin_commands() -> Vec<Vec<String>> {
    let plugin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../editors/claude-code");
    let read = |name: &str| -> Value {
        serde_json::from_str(&fs::read_to_string(plugin.join(name)).unwrap()).unwrap()
    };
    let mut commands = Vec::new();
    let hooks = read("hooks/hooks.json");
    for groups in hooks["hooks"].as_object().unwrap().values() {
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                let command = hook["command"].as_str().unwrap();
                let rest = command
                    .strip_prefix("\"${DEADHEAD_BIN:-deadhead}\" ")
                    .unwrap_or_else(|| panic!("{command} runs another binary"));
                commands.push(rest.split(' ').map(str::to_owned).collect());
            }
        }
    }
    let mcp = read(".mcp.json");
    for server in mcp["mcpServers"].as_object().unwrap().values() {
        assert_eq!(server["command"], "${DEADHEAD_BIN:-deadhead}");
        let args = server["args"].as_array().unwrap();
        commands.push(
            args.iter()
                .map(|a| a.as_str().unwrap().to_owned())
                .collect(),
        );
    }
    commands
}

#[test]
fn the_plugin_runs_only_commands_the_binary_accepts() {
    let cli = Cli::new();
    let commands = plugin_commands();
    assert_eq!(commands.len(), 3, "{commands:?}");
    for args in commands {
        let mut help: Vec<&str> = args.iter().map(String::as_str).collect();
        help.push("--help");
        let out = cli.run(&help);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
    }
}
