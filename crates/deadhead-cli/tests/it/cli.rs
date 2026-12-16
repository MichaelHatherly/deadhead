//! The `deadhead` binary end to end, ported from Dendro.jl's `test/cli.jl`. Every run points
//! `HOME`, `XDG_CONFIG_HOME` and the trust store at an empty directory, so a developer's own
//! config cannot change a result and no test writes it.

use crate::support;
use crate::support::repo;

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use assert_cmd::Command;
use deadhead_testkit::julia::guards;
use repo::{commit_all, gitrepo};
use support::{Cli, deepfn, modsrc, padding, s};
use tempfile::TempDir;

fn dir_with(file: &str, text: &str) -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join(file), text).unwrap();
    dir
}

#[test]
fn cli_help_and_version_exit_0() {
    let cli = Cli::new();
    assert_eq!(cli.code(&["--help"]), 0);
    assert_eq!(cli.code(&["-h"]), 0);
    assert_eq!(cli.code(&["--version"]), 0);
    assert_eq!(cli.code(&["check", "--help"]), 0);
    assert!(cli.stdout(&["--version"]).starts_with("deadhead "));
}

// `trust` and `untrust` share their target options, but `--config` means a different act in
// each: `untrust` forgets what was recorded for the file's directory and trusts nothing.
#[test]
fn cli_untrust_help_describes_forgetting() {
    let cli = Cli::new();
    let config = |command: &str| {
        let help = cli.stdout(&[command, "--help"]);
        let line = help.lines().find(|l| l.contains("--config <FILE>"));
        line.unwrap_or_default().to_owned()
    };
    assert!(
        config("trust").contains("Trust the scripts"),
        "{}",
        config("trust")
    );
    let untrust = config("untrust");
    assert!(
        untrust.contains("Forget") && !untrust.contains("Trust"),
        "{untrust}"
    );
}

#[test]
fn cli_usage_errors_exit_1() {
    let cli = Cli::new();
    assert_eq!(cli.code(&[]), 1);
    assert_eq!(cli.code(&["check"]), 1);
    assert_eq!(cli.code(&["check", "--bogus", "x"]), 1);
    assert_eq!(cli.code(&["check", "--format=toml", "x"]), 1);
    assert_eq!(cli.code(&["check", "--threads=0", "x"]), 1);
}

// A reachable function nesting six `if` blocks trips nesting_depth's high band, so the
// gate fails. The percentile-ranked report is never empty, so the gate reads the
// satisfiable floor, not every finding.
#[test]
fn cli_check_gates_on_the_high_floor() {
    let cli = Cli::new();
    let deep = dir_with("m.jl", &modsrc(&["d(1)"], &deepfn("d")));
    assert_eq!(cli.code(&["check", "--check", s(deep.path())]), 1);
    assert_eq!(cli.code(&["check", s(deep.path())]), 0);

    let flat = dir_with("m.jl", &modsrc(&["f(1)"], &guards("f", 6)));
    fs::write(flat.path().join("pad.jl"), padding(20)).unwrap();
    assert_eq!(cli.code(&["check", "--check", s(flat.path())]), 0);
    assert!(
        cli.stdout(&["check", "--all", s(flat.path())])
            .contains("cyclomatic 7")
    );
}

// A reader that stops early, `deadhead check src | head -1`, is not an error: every command
// ends quietly, and `--check` still exits by its gate.
#[test]
fn cli_output_into_a_closed_pipe_ends_quietly() {
    let cli = Cli::new();
    let deep = dir_with("m.jl", &modsrc(&["d(1)"], &deepfn("d")));
    let dir = s(deep.path());
    let cases: [(&[&str], i32); 7] = [
        (&["check", dir], 0),
        (&["check", "--check", dir], 1),
        (&["check", "--format", "json", dir], 0),
        (&["graph", "coupling", dir], 0),
        (&["config", "show", dir], 0),
        (&["patterns", "test", dir], 0),
        (&["cache", "info"], 0),
    ];
    for (args, code) in cases {
        let out = cli.run_into_closed_pipe(args);
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?}: {err}");
        assert!(err.is_empty(), "{args:?}: {err}");
    }
}

// The command line has no flag forcing a language, so the error points at the config table
// that registers an extension.
#[test]
fn cli_names_the_remedy_for_a_file_no_language_claims() {
    let cli = Cli::new();
    let dir = dir_with("notes.txt", "x\n");
    let out = cli.run(&["check", s(&dir.path().join("notes.txt"))]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("notes.txt"), "{err}");
    assert!(err.contains("[languages."), "{err}");
    assert!(!err.contains("pass a language"), "{err}");
}

#[test]
fn cli_reports_input_errors_cleanly() {
    let cli = Cli::new();
    let clean = dir_with("f.jl", "function f(x)\n    return x\nend\n");
    let dir = s(clean.path());
    let cases: [&[&str]; 6] = [
        &["check", "--cut=abc", dir],
        &["check", "--cut=-0.5", dir],
        &["check", "--cut=NaN", dir],
        &["check", "--config=/no/such.toml", dir],
        &["check", "/no/such/path"],
        &["check", "--no-config", "--config=x", dir],
    ];
    for args in cases {
        let out = cli.run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(!err.contains("panicked"), "{args:?}: {err}");
    }

    let bad = clean.path().join("bad.toml");
    fs::write(&bad, "cut = =\n").unwrap();
    let flag = format!("--config={}", s(&bad));
    assert_eq!(cli.code(&["check", &flag, dir]), 1);

    // A value that parses as TOML but is malformed for its field exits cleanly too.
    let malformed = clean.path().join("band.toml");
    fs::write(&malformed, "[bands]\ncyclomatic = [5]\n").unwrap();
    let flag = format!("--config={}", s(&malformed));
    let out = cli.run(&["check", &flag, dir]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .starts_with("error: ")
    );
}

#[test]
fn cli_rejects_a_missing_library_directory() {
    let cli = Cli::new();
    let clean = dir_with("f.jl", "function f(x)\n    return x\nend\n");
    let args = ["check", "--library=Dep=/no/such/dir", s(clean.path())];
    assert_eq!(cli.code(&args), 1);
}

// An existing directory with no source in the scan's languages reads nothing, as a missing
// one would, so the scan says so instead of running a library pass that cannot fire.
#[test]
fn cli_warns_on_a_library_holding_nothing_to_compare() {
    let cli = Cli::new();
    let clean = dir_with("f.jl", "function f(x)\n    return x\nend\n");
    let empty = TempDir::new().unwrap();
    let flag = format!("--library=Dep={}", s(empty.path()));
    let out = cli.run(&["check", &flag, s(clean.path())]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("warning: library `Dep` holds no file"),
        "{stderr}"
    );
    assert!(stderr.contains(s(empty.path())), "{stderr}");
}

// A public whole-function match at full coverage is a `high` finding, so `--check` fails
// on it, and the flag can name the library its evidence is labelled with.
#[test]
fn cli_library_indexes_a_reference_corpus_and_can_name_it() {
    let dir = TempDir::new().unwrap();
    let (proj, lib) = (dir.path().join("proj/src"), dir.path().join("dep/src"));
    fs::create_dir_all(&proj).unwrap();
    fs::create_dir_all(&lib).unwrap();
    let chain = |name: &str| {
        let mut body = format!("function {name}({name}0)\n");
        for i in 1..=6 {
            let _ = writeln!(body, "    {name}{i} = {name}{} + {i}", i - 1);
        }
        body + &format!("    return {name}6\nend\n")
    };
    fs::write(proj.join("util.jl"), chain("chunk_by")).unwrap();
    let dep = format!("module Dep\nexport partition\n{}end\n", chain("partition"));
    fs::write(lib.join("Dep.jl"), dep).unwrap();
    let cli = Cli::new();
    let named = format!("--library=IterTools={}", s(&lib));
    let args = ["check", "--check", &named, s(&proj)];
    assert_eq!(cli.code(&args), 1);
    let report = cli.stdout(&args);
    assert!(report.contains("library_duplicate 100 (high)"), "{report}");
    assert!(report.contains("IterTools.partition public"), "{report}");
    let bare = format!("--library={}", s(&lib));
    let report = cli.stdout(&["check", &bare, s(&proj)]);
    assert!(report.contains("dep.partition public"), "{report}");
}

#[test]
fn cli_github_format_emits_annotations() {
    let cli = Cli::new();
    let dir = dir_with("f.jl", &guards("f", 6));
    let out = cli.run(&["check", "--format=github", s(dir.path())]);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("::warning") || text.contains("::error"),
        "{text}"
    );
}

#[test]
fn cli_json_format_emits_the_findings_schema() {
    let cli = Cli::new();
    let dir = dir_with(
        "s.jl",
        "# deadhead-ignore: parameter_count\nfunction f(a, b, c, d, e, f)\nend\n",
    );
    let text = cli.stdout(&["check", "--format=json", s(dir.path())]);
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["schema"], 3);
    let findings = json["findings"].as_array().unwrap();
    // The JSON keeps suppressed findings, marked, as the schema promises.
    assert!(
        findings
            .iter()
            .any(|f| f["metric"] == "parameter_count" && f["suppressed"] == true)
    );
    assert!(findings.iter().any(|f| f["metric"] == "empty_body"));
}

#[test]
fn cli_text_report_leaves_suppressed_findings_out_and_counts_them() {
    let cli = Cli::new();
    let dir = dir_with(
        "s.jl",
        "# deadhead-ignore: parameter_count\nfunction f(a, b, c, d, e, f)\nend\n",
    );
    let text = cli.stdout(&["check", s(dir.path())]);
    assert!(text.contains("empty_body"), "{text}");
    assert!(!text.contains("parameter_count"), "{text}");
    assert!(
        text.contains("1 finding(s) suppressed by directives"),
        "{text}"
    );
}

/// Four files of one to four guards, inside the cyclomatic band, beside padding enough to
/// rank them.
fn small_guards() -> TempDir {
    let dir = TempDir::new().unwrap();
    for (i, n) in [1, 2, 3, 4].into_iter().enumerate() {
        fs::write(dir.path().join(format!("g{i}.jl")), guards("g", n)).unwrap();
    }
    fs::write(dir.path().join("pad.jl"), padding(20)).unwrap();
    dir
}

#[test]
fn cli_cut_moves_the_percentile_flag() {
    let cli = Cli::new();
    let dir = small_guards();
    let count = |cut: &str| {
        cli.stdout(&["check", "--all", &format!("--cut={cut}"), s(dir.path())])
            .matches("cyclomatic")
            .count()
    };
    assert!(count("0.1") > count("0.99"));
}

// Guards this small stay inside the cyclomatic band, so any cyclomatic finding is fired by
// its percentile alone: hidden from the text report by default, counted, and kept in JSON.
#[test]
fn cli_text_report_hides_percentile_only_findings_unless_all() {
    let cli = Cli::new();
    let dir = small_guards();
    let text = cli.stdout(&["check", "--cut=0.1", s(dir.path())]);
    assert!(!text.contains("cyclomatic"), "{text}");
    assert!(
        text.contains("ranked by percentile alone hidden; --all shows them"),
        "{text}"
    );
    let all = cli.stdout(&["check", "--all", "--cut=0.1", s(dir.path())]);
    assert!(all.contains("cyclomatic"), "{all}");
    assert!(!all.contains("hidden"), "{all}");
    let json = cli.stdout(&["check", "--format=json", "--cut=0.1", s(dir.path())]);
    assert!(json.contains("\"cyclomatic\""), "{json}");
}

#[test]
fn cli_reads_the_repo_config_unless_told_not_to() {
    let cli = Cli::new();
    // `run` calls `f`, so the unreferenced pass stays quiet and cyclomatic is the only band
    // in play.
    let dir = dir_with("f.jl", &modsrc(&["f(1)"], &guards("f", 3)));
    fs::write(
        dir.path().join(".deadhead.toml"),
        "[bands]\ncyclomatic = [2, 3]\n",
    )
    .unwrap();
    assert_eq!(cli.code(&["check", "--check", s(dir.path())]), 1);
    assert_eq!(
        cli.code(&["check", "--check", "--no-config", s(dir.path())]),
        0
    );
}

// The pattern rules come from the repo's own `.deadhead/patterns` and the user-global
// directory beside the user config, both found the way the config files are.
#[test]
fn cli_runs_repo_and_user_pattern_rules() {
    let cli = Cli::new();
    let dir = dir_with("f.jl", &modsrc(&["f(1)"], "f(x) = while x\n    g()\nend\n"));
    fs::write(
        dir.path().join(".deadhead.toml"),
        "[patterns.no_loops]\nmessage = \"m\"\nseverity = \"high\"\n\n\
         [patterns.never_fires]\nmessage = \"m\"\n",
    )
    .unwrap();
    let repo_dir = dir.path().join(".deadhead/patterns");
    fs::create_dir_all(&repo_dir).unwrap();
    fs::write(
        repo_dir.join("julia.patterns.scm"),
        "(while_statement) @no_loops\n",
    )
    .unwrap();
    let user_dir = cli.home.path().join("deadhead/patterns");
    fs::create_dir_all(&user_dir).unwrap();
    fs::write(
        user_dir.join("julia.patterns.scm"),
        "(macro_definition) @never_fires\n",
    )
    .unwrap();

    let out = cli.stdout(&["check", s(dir.path())]);
    assert!(out.contains("no_loops"), "{out}");
    assert!(out.contains("matched nothing: never_fires"), "{out}");
    assert_eq!(cli.code(&["check", "--check", s(dir.path())]), 1);
    assert_eq!(
        cli.code(&["check", "--check", "--no-config", s(dir.path())]),
        0
    );
}

// `patterns test` gates a project's own rules the way `check --check` gates its code: a
// fixture disagreeing with its rule prints the disagreement and exits 1.
#[test]
fn patterns_test_checks_rules_against_their_fixtures() {
    let cli = Cli::new();
    let dir = dir_with("f.jl", "f(x) = x\n");
    let pdir = dir.path().join(".deadhead/patterns");
    fs::create_dir_all(pdir.join("tests")).unwrap();
    fs::write(
        pdir.join("julia.patterns.scm"),
        "(while_statement) @loop_rule\n",
    )
    .unwrap();
    let fixture = pdir.join("tests/julia.jl");
    fs::write(&fixture, "while x # deadhead-expect: loop_rule\nend\n").unwrap();

    let out = cli.run(&["patterns", "test", s(dir.path())]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "No pattern rules declared.\n"
    );

    fs::write(
        dir.path().join(".deadhead.toml"),
        "[patterns.loop_rule]\nmessage = \"m\"\n",
    )
    .unwrap();
    let out = cli.run(&["patterns", "test", s(dir.path())]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "Pattern rules match their fixtures.\n"
    );

    fs::write(
        &fixture,
        "while x\nend\nwhile y # deadhead-expect: loop_rule\nend\n",
    )
    .unwrap();
    let out = cli.run(&["patterns", "test", s(dir.path())]);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.ends_with(":1  loop_rule  matched but not expected\n1 pattern fixture failure(s)\n"),
        "{text}"
    );
    let fixture = fixture.to_string_lossy().replace('\\', "/");
    assert!(text.starts_with(&fixture), "{text}");
}

#[test]
fn config_show_prints_the_resolved_config_as_toml() {
    let cli = Cli::new();
    let dir = dir_with("f.jl", "f(x) = x\n");
    fs::write(
        dir.path().join(".deadhead.toml"),
        "cut = 0.8\n[bands]\ncyclomatic = [2, 3]\n",
    )
    .unwrap();
    let out = cli.run(&["config", "show", s(dir.path())]);
    assert_eq!(out.status.code(), Some(0));
    let table: toml::Table = String::from_utf8(out.stdout).unwrap().parse().unwrap();
    assert_eq!(table["cut"].as_float(), Some(0.8));
    assert_eq!(table["bands"]["cyclomatic"], toml::Value::from(vec![2, 3]));

    let defaults = cli.stdout(&["config", "show", "--no-config", s(dir.path())]);
    let table: toml::Table = defaults.parse().unwrap();
    assert_eq!(table["cut"].as_float(), Some(0.95));
}

#[test]
fn config_show_prints_a_dialect_band_table_and_rejects_an_unknown_one() {
    let cli = Cli::new();
    let dir = dir_with("f.jl", "f(x) = x\n");
    let toml = dir.path().join(".deadhead.toml");
    fs::write(&toml, "[bands.tsx]\nfunction_length = [80, 150]\n").unwrap();
    let text = cli.stdout(&["config", "show", s(dir.path())]);
    assert!(
        text.contains("[bands.tsx]\nfunction_length = [80, 150]\n"),
        "{text}"
    );

    fs::write(&toml, "[bands.tsz]\nfunction_length = [80, 150]\n").unwrap();
    let out = cli.run(&["config", "show", s(dir.path())]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.starts_with("error: "), "{err}");
    assert!(err.contains("`[bands.tsz]`"), "{err}");
}

// A registered `javascript` replaces the one whose `jsx` dialect reads `.jsx`, so a scan
// rejects `[bands.jsx]`, and `config show` must say so too.
#[test]
fn config_show_rejects_a_dialect_band_table_a_scan_rejects() {
    let cli = Cli::new();
    let dir = dir_with("javascript.scm", "");
    fs::write(
        dir.path().join(".deadhead.toml"),
        "[languages.javascript]\nqueries = \".\"\n[bands.jsx]\nfunction_length = [80, 150]\n",
    )
    .unwrap();
    let out = cli.run(&["config", "show", s(dir.path())]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("`[bands.jsx]`"), "{err}");
}

#[test]
fn cli_since_ratchets_the_gate_against_a_base_ref() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("m.jl"), modsrc(&["big(0)"], &deepfn("big"))).unwrap();
    commit_all(&root, "already over band");

    // The absolute floor holds the committed violation, so the plain gate fails.
    assert_eq!(cli.code(&["check", "--check", s(&src)]), 1);
    // Every finding predates the ref, so the ratcheted gate is satisfiable.
    assert_eq!(cli.code(&["check", "--check", "--since=HEAD", s(&src)]), 0);

    let both = deepfn("big") + &deepfn("wide");
    fs::write(src.join("m.jl"), modsrc(&["big(0)", "wide(0)"], &both)).unwrap();
    assert_eq!(cli.code(&["check", "--check", "--since=HEAD", s(&src)]), 1);
    let report = cli.stdout(&["check", "--since=HEAD", s(&src)]);
    // `wide` copies `big`, so the new duplicate names both; `big`'s own depth predates HEAD.
    assert!(report.contains("wide  nesting_depth"), "{report}");
    assert!(!report.contains("big  nesting_depth"), "{report}");
}

/// Two functions sharing one loop, `alpha` opening with `extra` statements `beta` lacks.
fn loop_pair(extra: &str) -> String {
    let body = "    for item in items:\n        if item is None:\n            continue\n\
                \x20       if item.kind == \"a\":\n            total += item.weight * scale\n\
                \x20       elif item.kind == \"b\":\n            total -= item.weight\n\
                \x20       else:\n            total += 1\n        count += 1\n\
                \x20       if count > limit:\n            break\n    return total, count\n";
    let head =
        |name: &str| format!("def {name}(items, scale, limit):\n    total = 0\n    count = 0\n");
    format!("{}{extra}{body}\n\n{}{body}", head("alpha"), head("beta"))
}

// A block inside a near pair yields to the pair, so the base reports no `duplicate` for it.
// An edit that breaks the pair brings the block's cluster back, and the ratchet reads it
// against the clone that covered it at the base: duplication fell, nothing is new.
#[test]
fn cli_since_reads_a_block_the_base_covered_as_no_new_duplicate() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("m.py"), loop_pair("    scale = abs(scale)\n")).unwrap();
    commit_all(&root, "a near pair");
    let edited = loop_pair("    scale = abs(scale)\n    limit = max(limit, 1)\n");
    fs::write(src.join("m.py"), edited).unwrap();
    let plain = cli.stdout(&["check", s(&src)]);
    assert!(plain.contains("alpha  duplicate"), "{plain}");
    let report = cli.stdout(&["check", "--since=HEAD", s(&src)]);
    assert!(!report.contains("duplicate"), "{report}");
    assert_eq!(cli.code(&["check", "--check", "--since=HEAD", s(&src)]), 0);
}

// The base corpus is written to a fresh checkout on every run, so a generated-marker verdict
// keyed by its metadata is never read back: `--since` caches only the working tree's.
#[test]
fn cli_since_caches_no_verdict_for_the_base_checkout() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("a.jl"), "f(x) = x\n").unwrap();
    fs::write(src.join("b.jl"), "g(x) = x\n").unwrap();
    commit_all(&root, "two files");
    for _ in 0..3 {
        assert_eq!(cli.code(&["check", "--since=HEAD", s(&src)]), 0);
        let info = cli.stdout(&["cache", "info"]);
        assert!(info.contains("2 generated-marker verdicts"), "{info}");
    }
}

// A generated file is left out before parsing, and every output format lists it.
#[test]
fn cli_lists_a_generated_file_as_skipped() {
    let cli = Cli::new();
    let dir = dir_with("a.jl", "f(x) = x\n");
    fs::write(
        dir.path().join("gen.jl"),
        "# @generated by a tool\ng(x) = x\n",
    )
    .unwrap();
    let generated = dir.path().join("gen.jl");
    let text = cli.stdout(&["check", s(dir.path())]);
    let generated = generated.to_string_lossy().replace('\\', "/");
    let line = format!("  {generated}: generated, marked on line 1");
    assert!(text.contains(&line), "{text}");
    let json: serde_json::Value =
        serde_json::from_str(&cli.stdout(&["check", "--format", "json", s(dir.path())])).unwrap();
    assert_eq!(
        json["skipped_files"],
        serde_json::json!([{"path": generated, "reason": "generated_marker", "line": 1}])
    );
    let github = cli.stdout(&["check", "--format", "github", s(dir.path())]);
    assert!(github.contains("::notice file="), "{github}");
    fs::write(dir.path().join(".deadhead.toml"), "scan_generated = true\n").unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&cli.stdout(&["check", "--format", "json", s(dir.path())])).unwrap();
    assert_eq!(json["skipped_files"], serde_json::json!([]));
}

// The base corpus never writes a submodule's files, so the working tree must leave them out
// too, or `--since` would report every finding inside an unchanged submodule as new.
#[test]
fn cli_since_reports_nothing_inside_an_unchanged_submodule() {
    let cli = Cli::new();
    let (_upstream_guard, upstream, _) = gitrepo();
    fs::write(upstream.join("v.jl"), modsrc(&["big(0)"], &deepfn("big"))).unwrap();
    commit_all(&upstream, "vendored");
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("m.jl"), "f(x) = x\n").unwrap();
    let repo = git2::Repository::open(&root).unwrap();
    let mut sub = repo
        .submodule(s(&upstream), Path::new("src/sub"), true)
        .unwrap();
    sub.clone(None).unwrap();
    sub.add_finalize().unwrap();
    commit_all(&root, "add submodule");
    assert!(src.join("sub/.git").is_file());

    assert_eq!(cli.code(&["check", "--check", "--since=HEAD", s(&src)]), 0);
    let report = cli.stdout(&["check", "--all", s(&src)]);
    assert!(!report.contains("big"), "{report}");
}

// `base` scopes a report to changed lines and `since` differences two floors. A run
// naming both has asked two questions, so it is a usage error rather than a silent choice
// of one. The tree is clean, so exit 1 can only be the usage error.
#[test]
fn cli_rejects_since_with_base() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    let clean = modsrc(&["clean(1)"], "clean(c) = c + 1\n");
    fs::write(src.join("m.jl"), clean).unwrap();
    commit_all(&root, "clean base");
    assert_eq!(cli.code(&["check", "--check", s(&src)]), 0);
    let both = ["check", "--check", "--since=HEAD", "--base=HEAD", s(&src)];
    assert_eq!(cli.code(&both), 1);
}

#[test]
fn cli_base_scopes_the_report_to_changed_lines() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("m.jl"), "function f(x)\n    x\nend\n").unwrap();
    commit_all(&root, "init");
    fs::write(
        src.join("m.jl"),
        "function f(x)\n    x\nend\nfunction g(a, b, c, d, e, f)\n    1\nend\n",
    )
    .unwrap();
    let report = cli.stdout(&["check", "--base=HEAD", s(&src)]);
    assert!(report.contains("  g  parameter_count"), "{report}");
    assert!(!report.contains("  f  "), "{report}");
}

// A run reads one config, at the repository root, so a file in the scanned subdirectory is
// passed over; the scan names it and the flag that would read it.
#[test]
fn cli_warns_on_a_subdirectory_config_it_passes_over() {
    let cli = Cli::new();
    let (_guard, _root, src) = gitrepo();
    fs::write(src.join("m.jl"), "function f(x)\n    x\nend\n").unwrap();
    fs::write(src.join(".deadhead.toml"), "[rules]\nempty_catch = false\n").unwrap();
    let out = cli.run(&["check", s(&src)]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8(out.stderr).unwrap();
    let ignored = src.join(".deadhead.toml");
    let want = format!("warning: ignoring {}", ignored.display());
    assert!(stderr.contains(&want), "{stderr}");
    assert!(stderr.contains("--config"), "{stderr}");
    let flag = format!("--config={}", ignored.display());
    let out = cli.run(&["check", &flag, s(&src)]);
    assert_eq!(String::from_utf8(out.stderr).unwrap(), "");
}

// A bare file name has an empty parent, which names no directory to search from; the
// repository is found from the working directory, as `git` finds it.
#[test]
fn cli_base_finds_the_repository_from_a_bare_file_name() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("m.jl"), "function f(x)\n    x\nend\n").unwrap();
    commit_all(&root, "init");
    fs::write(
        src.join("m.jl"),
        "function g(a, b, c, d, e, f)\n    1\nend\n",
    )
    .unwrap();
    let out = cli.run_in(&src, &["check", "--base=HEAD", "m.jl"]);
    let report = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(report.contains("  g  parameter_count"), "{report}");
}

// `graph` prints a mermaid flowchart of one of the scan's graphs to stdout.
#[test]
fn graph_prints_each_view_as_mermaid() {
    let cli = Cli::new();
    let dir = dir_with("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n");
    fs::write(
        dir.path().join("a.jl"),
        "export entry\nentry() = shared()\n",
    )
    .unwrap();
    fs::write(dir.path().join("b.jl"), "shared() = 1\n").unwrap();
    for view in ["coupling", "reachability", "clones"] {
        for granularity in ["file", "unit"] {
            let args = ["graph", view, "--granularity", granularity, s(dir.path())];
            let out = cli.run(&args);
            assert_eq!(out.status.code(), Some(0), "{args:?}");
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(text.starts_with("flowchart LR\n"), "{args:?}: {text}");
        }
    }
    let file = cli.stdout(&["graph", "coupling", s(dir.path())]);
    assert!(file.contains("a_jl -->|1.0| b_jl"), "{file}");
    let all = cli.stdout(&[
        "graph",
        "reachability",
        "--granularity=unit",
        "--focus=all",
        s(dir.path()),
    ]);
    assert!(all.contains("entry"), "{all}");
}

// A diagram a default mermaid renderer refuses still prints, with a warning saying so.
#[test]
fn graph_warns_when_a_diagram_passes_mermaids_default_limits() {
    let cli = Cli::new();
    let body = "function f(x)\n    if x > 1\n        y = x + 1\n        return y * 2\n    end\n    return x - 2\nend\n";
    let dir = dir_with("a0.jl", body);
    for i in 1..=510 {
        fs::write(dir.path().join(format!("a{i}.jl")), body).unwrap();
    }
    let unit = cli.run(&["graph", "clones", "--granularity=unit", s(dir.path())]);
    assert_eq!(unit.status.code(), Some(0));
    let stderr = String::from_utf8(unit.stderr).unwrap();
    assert!(
        stderr.contains("with 510 links, past mermaid's default renderer limits"),
        "{stderr}"
    );
    assert!(
        stderr.contains("draw it with `--granularity file`"),
        "{stderr}"
    );
    assert!(
        String::from_utf8(unit.stdout)
            .unwrap()
            .starts_with("flowchart LR\n")
    );

    let file = cli.run(&["graph", "clones", s(dir.path())]);
    let stderr = String::from_utf8(file.stderr).unwrap();
    assert!(stderr.contains("narrow the paths"), "{stderr}");

    let small = dir_with("a.jl", body);
    fs::write(small.path().join("b.jl"), body).unwrap();
    let out = cli.run(&["graph", "clones", "--granularity=unit", s(small.path())]);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!stderr.contains("mermaid"), "{stderr}");
}

#[test]
fn graph_rejects_a_bad_view_or_option() {
    let cli = Cli::new();
    let dir = dir_with("a.jl", "f(x) = x\n");
    let p = s(dir.path());
    assert_eq!(cli.code(&["graph", "nope", p]), 1);
    assert_eq!(cli.code(&["graph", "coupling", "--granularity=nope", p]), 1);
    assert_eq!(cli.code(&["graph", "coupling", "--focus=nope", p]), 1);
    assert_eq!(cli.code(&["graph", "coupling", "--context=-1", p]), 1);
    // The change view compares against a revision, so it has nothing to draw without one.
    let out = cli.run(&["graph", "change", p]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("needs a `base` git ref")
    );
}

#[test]
fn graph_change_draws_the_edges_an_edit_moved() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::write(src.join("mod.jl"), "include(\"a.jl\")\ninclude(\"b.jl\")\n").unwrap();
    fs::write(src.join("a.jl"), "export entry\nentry() = 1\n").unwrap();
    fs::write(src.join("b.jl"), "export shared\nshared() = 1\n").unwrap();
    commit_all(&root, "base");
    fs::write(src.join("a.jl"), "export entry\nentry() = shared()\n").unwrap();
    let out = cli.stdout(&["graph", "change", "--base=HEAD", s(&src)]);
    assert!(out.contains("a_jl ==>|new: shared| b_jl"), "{out}");
}

// Each root matches the ignore patterns relative to itself, so with nested roots `src` leaves
// out `b/x.jl` while `src/b` reads it. The base must walk both roots, as the head does.
#[test]
fn graph_change_walks_the_base_from_every_nested_root() {
    let cli = Cli::new();
    let (_guard, root, src) = gitrepo();
    fs::create_dir(src.join("b")).unwrap();
    fs::write(root.join(".deadhead.toml"), "ignore = [\"b/x.jl\"]\n").unwrap();
    fs::write(src.join("m.jl"), "include(\"y.jl\")\ninclude(\"b/x.jl\")\n").unwrap();
    fs::write(src.join("y.jl"), "export y\ny() = x()\n").unwrap();
    fs::write(src.join("b/x.jl"), "export x\nx() = 1\n").unwrap();
    commit_all(&root, "base");
    let out = cli.stdout(&["graph", "change", "--base=HEAD", s(&src), s(&src.join("b"))]);
    assert_eq!(out, "flowchart LR\n");
}

// --- Scripted rules -----------------------------------------------------------------------

/// A scalar counting each unit's decision points, and a flag firing at every comment that
/// holds a to-do marker.
const DECISIONS_LUA: &str = r#"
local M = { layout = 3 }
function M.measure(t)
  local out = {}
  for i = 0, t:unit_count() - 1 do
    local n = 0
    for root in t:unit_nodes(i) do
      for d in t:descendants(root) do
        if t:is(d, "decision") then n = n + 1 end
      end
    end
    out[#out + 1] = n
  end
  return out
end
return M
"#;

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

const SCRIPTS_TOML: &str = "[scripts.decisions]\nscript = \"lint/decisions.lua\"\n\
     kind = \"scalar\"\nband = [2, 3]\nscope = \"callable\"\n\n\
     [scripts.todo_left]\nscript = \"lint/todo.lua\"\nseverity = \"high\"\n";

/// A repository with a `.deadhead.toml` declaring both scripted rules, and `files` written
/// under `src/`.
fn scripted_repo(files: &[(&str, String)]) -> (TempDir, std::path::PathBuf) {
    let (tmp, root, _) = gitrepo();
    fs::create_dir_all(root.join("lint")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("lint/decisions.lua"), DECISIONS_LUA).unwrap();
    fs::write(root.join("lint/todo.lua"), TODO_LUA).unwrap();
    fs::write(root.join(".deadhead.toml"), SCRIPTS_TOML).unwrap();
    for (name, text) in files {
        fs::write(root.join("src").join(name), text).unwrap();
    }
    commit_all(&root, "init");
    (tmp, root)
}

fn json_findings(out: &[u8]) -> Vec<serde_json::Value> {
    let doc: serde_json::Value = serde_json::from_slice(out).unwrap();
    doc["findings"].as_array().unwrap().clone()
}

fn of_metric<'f>(findings: &'f [serde_json::Value], metric: &str) -> Vec<&'f serde_json::Value> {
    findings.iter().filter(|f| f["metric"] == metric).collect()
}

// `graph` scans with the same script host as `check`, so a config declaring scripted rules
// draws rather than failing for want of a host, and takes `--trust-repo` as `check` does.
#[test]
fn graph_runs_a_config_declaring_lua_rules() {
    let (_tmp, root) = scripted_repo(&[("a.jl", modsrc(&["f(1)"], "f(x) = x\n"))]);
    let src = root.join("src");
    for args in [
        &["graph", "coupling", s(&src)][..],
        &["graph", "coupling", "--trust-repo", s(&src)][..],
    ] {
        let out = Cli::new().run(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {stderr}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.starts_with("flowchart LR\n"), "{args:?}: {text}");
    }
}

/// A scripted repository whose `a.jl` holds a to-do comment and four guards, whose `b.jl`
/// accepts its to-do comment with a directive that also names an unknown rule, beside
/// padding enough to rank.
fn lua_rules_repo() -> (TempDir, std::path::PathBuf) {
    scripted_repo(&[
        (
            "a.jl",
            modsrc(&["f(1)"], &format!("# TODO tidy\n{}", guards("f", 4))),
        ),
        (
            "b.jl",
            modsrc(
                &["g(1)"],
                "# deadhead-ignore: todo_left, no_such_rule\n# TODO later\ng(x) = x\n",
            ),
        ),
        ("pad.jl", padding(20)),
    ])
}

/// Each finding's first file name, without its directory, and its `suppressed` value.
fn file_names_and_suppressed(findings: &[&serde_json::Value]) -> Vec<(String, serde_json::Value)> {
    findings
        .iter()
        .map(|f| {
            let file = f["locations"][0]["file"].as_str().unwrap().to_owned();
            (
                file.rsplit('/').next().unwrap().to_owned(),
                f["suppressed"].clone(),
            )
        })
        .collect()
}

// A config's Lua rules run in the per-file stage and are scored, suppressed and reported
// like built-ins: a scalar by its band and its percentile, a flag at its declared severity,
// a `deadhead-ignore` naming one accepted and an unknown name still warned about.
#[test]
fn cli_runs_lua_rules_declared_in_the_config() {
    let (_tmp, root) = lua_rules_repo();
    let cli = Cli::trusting(&root);
    let out = cli.run(&["check", "--format", "json", s(&root.join("src"))]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("no_such_rule"), "{stderr}");
    assert!(!stderr.contains("`todo_left`"), "{stderr}");
    let findings = json_findings(&out.stdout);

    // The padding's decisions sit in its own bands, which say nothing about `f`.
    let decisions: Vec<_> = of_metric(&findings, "decisions")
        .into_iter()
        .filter(|f| f["locations"][0]["unit"] == "f")
        .collect();
    assert_eq!(decisions.len(), 1, "{findings:#?}");
    assert_eq!(decisions[0]["kind"], "scalar");
    assert_eq!(decisions[0]["value"], 4);
    assert_eq!(decisions[0]["absolute"], "high");
    assert!(decisions[0]["percentile"].is_number());
    assert_eq!(decisions[0]["locations"][0]["unit"], "f");

    let todos = of_metric(&findings, "todo_left");
    assert_eq!(
        file_names_and_suppressed(&todos),
        [
            ("a.jl".to_owned(), serde_json::Value::Bool(false)),
            ("b.jl".to_owned(), serde_json::Value::Bool(true)),
        ]
    );
    assert!(
        todos
            .iter()
            .all(|f| f["kind"] == "flag" && f["absolute"] == "high")
    );

    // The unsuppressed high flag and scalar are in the error floor.
    assert_eq!(cli.code(&["check", "--check", s(&root.join("src"))]), 1);
    let text = cli.stdout(&["check", s(&root.join("src"))]);
    assert!(text.contains("decisions 4"), "{text}");
}

#[test]
fn cli_config_show_lists_lua_rules() {
    let (_tmp, root) = scripted_repo(&[]);
    let cli = Cli::new();
    let text = cli.stdout(&["config", "show", s(&root)]);
    let table: toml::Table = text.parse().unwrap();
    let scripts = table["scripts"].as_table().unwrap();
    let decisions = scripts["decisions"].as_table().unwrap();
    let script = Path::new(decisions["script"].as_str().unwrap());
    assert!(script.is_absolute(), "{text}");
    assert!(script.ends_with("lint/decisions.lua"), "{text}");
    assert_eq!(decisions["kind"].as_str(), Some("scalar"));
    assert_eq!(decisions["band"], toml::Value::from(vec![2, 3]));
    assert_eq!(scripts["todo_left"]["severity"].as_str(), Some("high"));
    assert_eq!(table["rules"]["todo_left"].as_bool(), Some(true));
}

// A script that fails on a file stops the scan, and the message names the script, the rule
// and the file: a rule that silently read nothing would report a clean file.
#[test]
fn cli_fails_on_a_lua_rule_error_naming_script_rule_and_file() {
    let (_tmp, root) = scripted_repo(&[("a.jl", modsrc(&["f(1)"], "f(x) = x\n"))]);
    fs::write(
        root.join("lint/todo.lua"),
        "local M = { layout = 3 }\nfunction M.measure(t)\n  error('todo scan broke')\nend\nreturn M\n",
    )
    .unwrap();
    let out = Cli::trusting(&root).run(&["check", s(&root.join("src"))]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    for part in ["todo scan broke", "`todo_left`", "lint/todo.lua", "a.jl"] {
        assert!(stderr.contains(part), "{part:?} missing from {stderr}");
    }
    assert_eq!(stderr.matches("todo scan broke").count(), 1, "{stderr}");
}

/// The stderr of a check whose `todo_left` script is `lua`, run on one thread under a 0.5 s
/// script time limit, after checking it failed within 30 s.
fn stderr_past_time_limit(lua: &str) -> String {
    let (_tmp, root) = scripted_repo(&[("a.jl", modsrc(&["f(1)"], "f(x) = x\n"))]);
    fs::write(root.join("lint/todo.lua"), lua).unwrap();
    let started = std::time::Instant::now();
    let out = Cli::trusting(&root).run_env(
        &["check", "--threads", "1", s(&root.join("src"))],
        "DEADHEAD_SCRIPT_TIMEOUT",
        "0.5",
        std::time::Duration::from_mins(1),
    );
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    stderr
}

// A script that never returns is stopped at the time limit rather than hanging the scan.
// Interpreted code takes a hook and fails as any script error does, naming the file.
#[test]
fn a_lua_rule_past_its_time_limit_is_stopped_in_the_interpreter() {
    let stderr = stderr_past_time_limit(
        "local M = { layout = 3 }\nfunction M.measure(t)\n  while true do end\nend\n\
         jit.off(M.measure, true)\nreturn M\n",
    );
    for part in ["ran past", "0.5 s", "`todo_left`", "lint/todo.lua", "a.jl"] {
        assert!(stderr.contains(part), "{part:?} missing from {stderr}");
    }
}

// A loop LuaJIT has compiled takes no hook, so the watchdog ends the process with an error.
#[test]
fn a_compiled_lua_loop_past_its_time_limit_ends_the_process() {
    let stderr = stderr_past_time_limit(
        "local M = { layout = 3 }\nfunction M.measure(t)\n  while true do end\nend\nreturn M\n",
    );
    for part in ["ran past", "lint/todo.lua", "measure"] {
        assert!(stderr.contains(part), "{part:?} missing from {stderr}");
    }
}

fn json_doc(out: &[u8]) -> serde_json::Value {
    serde_json::from_slice(out).unwrap()
}

/// The rule of each script the JSON report `doc` lists under `list`.
fn script_rules(doc: &serde_json::Value, list: &str) -> Vec<String> {
    doc[list]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["rule"].as_str().unwrap().to_owned())
        .collect()
}

fn skipped_rules(doc: &serde_json::Value) -> Vec<String> {
    script_rules(doc, "skipped_scripts")
}

/// The lines of `text` that start with `prefix`.
fn lines_starting<'t>(text: &'t str, prefix: &str) -> Vec<&'t str> {
    text.lines().filter(|l| l.starts_with(prefix)).collect()
}

// An untrusted repository's scripts never run. Every report says so, naming the rules it
// skipped and the command that would run them, so a clean report is never mistaken for one
// those rules checked.
#[test]
fn cli_skips_untrusted_repo_scripts_and_lists_them_in_every_format() {
    let (_tmp, root) = scripted_repo(&[("a.jl", modsrc(&["f(1)"], "# TODO tidy\nf(x) = x\n"))]);
    let canonical = dunce::canonicalize(&root).unwrap();
    let command = format!("deadhead trust {}", canonical.display());
    let src = root.join("src");
    let cli = Cli::new();

    let out = cli.run(&["check", "--format", "json", s(&src)]);
    assert!(out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.matches(&command).count(), 2, "{stderr}");
    for rule in ["`decisions`", "`todo_left`"] {
        assert!(stderr.contains(rule), "{rule} missing from {stderr}");
    }
    let doc = json_doc(&out.stdout);
    assert_eq!(skipped_rules(&doc), ["decisions", "todo_left"]);
    assert_eq!(
        of_metric(&json_findings(&out.stdout), "todo_left"),
        [] as [&serde_json::Value; 0]
    );

    let text = cli.stdout(&["check", s(&src)]);
    assert!(text.contains("script rule(s) skipped"), "{text}");
    assert!(
        text.contains("`todo_left`") && text.contains(&command),
        "{text}"
    );
    let gated = cli.stdout(&["check", "--check", s(&src)]);
    assert!(gated.contains("`todo_left`"), "{gated}");

    let github = cli.stdout(&["check", "--format", "github", s(&src)]);
    let warnings = lines_starting(&github, "::warning title=deadhead%3A skipped script::");
    assert_eq!(warnings.len(), 2, "{github}");

    let shown = cli.stdout(&["config", "show", s(&root)]);
    assert!(shown.parse::<toml::Table>().is_ok(), "{shown}");
    let notes = lines_starting(&shown, "# skipped");
    assert_eq!(notes.len(), 2, "{shown}");
    assert!(notes.iter().all(|l| l.contains(&command)), "{shown}");
    assert!(
        !cli.home.path().join("trust").exists(),
        "a scan wrote the store"
    );
}

/// A scripted repository with a to-do comment in `src/a.jl`, and what `deadhead trust` under `cli`
/// printed for it.
fn trusted_todo_repo(cli: &Cli) -> (TempDir, std::path::PathBuf, String) {
    let (tmp, root) = todo_repo();
    let trusted = cli.stdout(&["trust", s(&root.join("src"))]);
    (tmp, root, trusted)
}

// `deadhead trust` lets a repository's scripts run, and `--list` shows what is recorded.
#[test]
fn cli_trust_runs_repo_scripts_and_lists_them() {
    let cli = Cli::new();
    let (_tmp, root, trusted) = trusted_todo_repo(&cli);
    let canonical = dunce::canonicalize(&root).unwrap();
    let src = root.join("src");
    assert!(trusted.contains("lint/todo.lua"), "{trusted}");
    assert!(
        trusted.contains(&canonical.display().to_string()),
        "{trusted}"
    );

    let out = cli.run(&["check", "--format", "json", s(&src)]);
    assert!(String::from_utf8_lossy(&out.stderr).is_empty());
    assert_eq!(
        skipped_rules(&json_doc(&out.stdout)),
        [] as [std::string::String; 0]
    );
    assert_eq!(of_metric(&json_findings(&out.stdout), "todo_left").len(), 1);
    assert!(
        !cli.stdout(&["config", "show", s(&root)])
            .contains("# skipped")
    );

    let listed = cli.stdout(&["trust", "--list"]);
    assert!(
        listed.contains(&canonical.display().to_string()),
        "{listed}"
    );
    assert!(listed.contains("lint/decisions.lua"), "{listed}");
}

// A trusted script stops running once it changes, and `deadhead untrust` takes the trust
// back.
#[test]
fn cli_trust_ends_when_a_script_changes_or_on_untrust() {
    let cli = Cli::new();
    let (_tmp, root, _) = trusted_todo_repo(&cli);
    let canonical = dunce::canonicalize(&root).unwrap();
    let src = root.join("src");
    fs::write(
        root.join("lint/todo.lua"),
        TODO_LUA.replace("TODO", "FIXME"),
    )
    .unwrap();
    let out = cli.run(&["check", "--format", "json", s(&src)]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("changed since it was trusted"), "{stderr}");
    assert_eq!(skipped_rules(&json_doc(&out.stdout)), ["todo_left"]);

    assert!(cli.run(&["untrust", s(&root)]).status.success());
    let out = cli.run(&["check", "--format", "json", s(&src)]);
    assert_eq!(
        skipped_rules(&json_doc(&out.stdout)),
        ["decisions", "todo_left"]
    );
    assert!(
        !cli.stdout(&["trust", "--list"])
            .contains(&canonical.display().to_string())
    );
}

fn opted_in_rules(doc: &serde_json::Value) -> Vec<String> {
    script_rules(doc, "opted_in_scripts")
}

/// A way to run a repository's scripts for one run without recorded trust: the flag it
/// adds, the `DEADHEAD_TRUST_REPO` value it sets, and the name reports give it.
#[derive(Clone, Copy)]
struct OptIn {
    flag: Option<&'static str>,
    env: Option<&'static str>,
    name: &'static str,
}

/// A scripted repository with a to-do comment in `src/a.jl`.
fn todo_repo() -> (TempDir, std::path::PathBuf) {
    scripted_repo(&[("a.jl", modsrc(&["f(1)"], "# TODO tidy\nf(x) = x\n"))])
}

// CI checks out a repository nobody ran `deadhead trust` in. `--trust-repo`, or
// `DEADHEAD_TRUST_REPO=1`, runs its scripts for that one run, so `--check` gates on them;
// every report says they ran under the opt-in, and nothing is recorded.
fn assert_opt_in_runs_repo_scripts_for_one_run(opt_in: OptIn) {
    let (_tmp, root) = todo_repo();
    let src = root.join("src");
    let cli = Cli::new();
    let OptIn { flag, env, name } = opt_in;
    let run = |args: &[&str]| {
        let mut all: Vec<&str> = args.to_vec();
        all.extend(flag);
        all.push(s(&src));
        cli.run_with(&all, env)
    };
    let gated = run(&["check", "--check"]);
    assert_eq!(gated.status.code(), Some(1), "{name}");
    let text = String::from_utf8_lossy(&gated.stdout);
    for part in ["todo_left (high)", "ran without recorded trust", name] {
        assert!(text.contains(part), "{part:?} missing from {text}");
    }
    let stderr = String::from_utf8_lossy(&gated.stderr);
    assert_eq!(stderr.matches(name).count(), 2, "{stderr}");

    let json = run(&["check", "--format", "json"]);
    let doc = json_doc(&json.stdout);
    assert_eq!(opted_in_rules(&doc), ["decisions", "todo_left"]);
    assert_eq!(skipped_rules(&doc), [] as [std::string::String; 0]);
    assert_eq!(
        of_metric(&json_findings(&json.stdout), "todo_left").len(),
        1
    );

    let github = String::from_utf8(run(&["check", "--format", "github"]).stdout).unwrap();
    let notices = lines_starting(&github, "::notice title=deadhead%3A untrusted script::");
    assert_eq!(notices.len(), 2, "{github}");

    assert_config_show_notes_opt_in(&cli, &root, opt_in);
    assert!(
        !cli.home.path().join("trust").exists(),
        "an opt-in wrote the store"
    );
}

/// Checks that `config show` under `opt_in` notes each script as trusted for this run.
fn assert_config_show_notes_opt_in(cli: &Cli, root: &Path, opt_in: OptIn) {
    let mut show = vec!["config", "show"];
    show.extend(opt_in.flag);
    show.push(s(root));
    let shown = String::from_utf8(cli.run_with(&show, opt_in.env).stdout).unwrap();
    assert!(shown.parse::<toml::Table>().is_ok(), "{shown}");
    let notes = lines_starting(&shown, "# trusted for this run");
    assert_eq!(notes.len(), 2, "{shown}");
    assert!(notes.iter().all(|l| l.contains(opt_in.name)), "{shown}");
    assert!(!shown.contains("# skipped"), "{shown}");
}

#[test]
fn cli_trust_repo_flag_runs_repo_scripts_for_one_run() {
    assert_opt_in_runs_repo_scripts_for_one_run(OptIn {
        flag: Some("--trust-repo"),
        env: None,
        name: "--trust-repo",
    });
}

#[test]
fn cli_trust_repo_env_runs_repo_scripts_for_one_run() {
    assert_opt_in_runs_repo_scripts_for_one_run(OptIn {
        flag: None,
        env: Some("1"),
        name: "DEADHEAD_TRUST_REPO=1",
    });
}

// Without an opt-in, or with `DEADHEAD_TRUST_REPO=0`, an untrusted repository's scripts are
// skipped, and any other value is an error.
#[test]
fn cli_runs_no_repo_scripts_without_an_opt_in() {
    let (_tmp, root) = todo_repo();
    let src = root.join("src");
    let cli = Cli::new();
    let plain = cli.stdout(&["check", "--check", s(&src)]);
    assert!(!plain.contains("todo_left (high)"), "{plain}");
    let off = cli.run_with(&["check", "--format", "json", s(&src)], Some("0"));
    assert_eq!(
        skipped_rules(&json_doc(&off.stdout)),
        ["decisions", "todo_left"]
    );
    let bad = cli.run_with(&["check", s(&src)], Some("yes"));
    assert_eq!(bad.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("DEADHEAD_TRUST_REPO"), "{stderr}");
}

// A user-global config's scripts are the user's own and run with nothing trusted.
#[test]
fn cli_runs_user_global_scripts_untrusted() {
    let (_tmp, root) = scripted_repo(&[("a.jl", modsrc(&["f(1)"], "# TODO tidy\nf(x) = x\n"))]);
    fs::remove_file(root.join(".deadhead.toml")).unwrap();
    let cli = Cli::new();
    let global = cli.home.path().join("deadhead");
    fs::create_dir_all(global.join("lint")).unwrap();
    fs::write(global.join("lint/todo.lua"), TODO_LUA).unwrap();
    fs::write(
        global.join("config.toml"),
        "[scripts.todo_left]\nscript = \"lint/todo.lua\"\n",
    )
    .unwrap();
    let out = cli.run(&["check", "--format", "json", s(&root.join("src"))]);
    assert!(String::from_utf8_lossy(&out.stderr).is_empty());
    assert_eq!(
        skipped_rules(&json_doc(&out.stdout)),
        [] as [std::string::String; 0]
    );
    assert_eq!(of_metric(&json_findings(&out.stdout), "todo_left").len(), 1);
    let trusted = cli.stdout(&["trust", s(&root)]);
    assert!(trusted.contains("no repository scripts"), "{trusted}");
}

/// A small corpus over three files, with nesting, guards and a clone between two of them.
fn cached_corpus() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("a.jl"), deepfn("deep") + &guards("g", 4)).unwrap();
    fs::write(dir.path().join("b.jl"), guards("h", 12)).unwrap();
    fs::write(dir.path().join("c.jl"), guards("k", 12)).unwrap();
    dir
}

/// The environment's digest cache directory.
fn digests_dir(cli: &Cli) -> std::path::PathBuf {
    cli.home.path().join("cache").join("digests")
}

/// The pack files in the environment's digest cache.
fn packs(cli: &Cli) -> Vec<std::path::PathBuf> {
    fs::read_dir(digests_dir(cli)).map_or(Vec::new(), |dir| {
        dir.map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "pack"))
            .collect()
    })
}

// A run reading every digest and the near-clone pairs back from the cache prints what the
// run that wrote them did, byte for byte, and `--no-cache` neither reads nor writes one.
#[test]
fn cli_check_reads_its_digests_back_byte_for_byte() {
    let corpus = cached_corpus();
    let cli = Cli::new();
    let args = ["check", "--format", "json", s(corpus.path())];
    let cold = cli.run(&args);
    assert!(cold.status.success());
    let info = cli.stdout(&["cache", "info"]);
    assert!(
        info.contains("3 file digests, 1 near-clone pair set, 3 generated-marker verdicts"),
        "{info}"
    );
    let warm = cli.run(&args);
    assert_eq!(warm.stdout, cold.stdout);
    assert_eq!(warm.stderr, cold.stderr);

    let uncached = Cli::new();
    let out = uncached.run(&["check", "--no-cache", "--format", "json", s(corpus.path())]);
    assert_eq!(out.stdout, cold.stdout);
    assert!(!digests_dir(&uncached).exists());
    let graph = uncached.run(&["graph", "coupling", "--no-cache", s(corpus.path())]);
    assert!(graph.status.success());
    assert!(!digests_dir(&uncached).exists());
    let graph_cached = cli.run(&["graph", "coupling", s(corpus.path())]);
    assert_eq!(graph_cached.stdout, graph.stdout);
}

#[test]
fn cli_cache_info_and_clear() {
    let corpus = cached_corpus();
    let cli = Cli::new();
    let empty = cli.stdout(&["cache", "info"]);
    assert!(empty.contains("0 entries"), "{empty}");
    assert!(empty.contains(s(&digests_dir(&cli))), "{empty}");
    cli.run(&["check", s(corpus.path())]);
    let info = cli.stdout(&["cache", "info"]);
    assert!(info.contains("7 entries"), "{info}");
    assert!(
        info.contains("3 file digests, 1 near-clone pair set, 3 generated-marker verdicts"),
        "{info}"
    );
    let cleared = cli.stdout(&["cache", "clear"]);
    assert!(cleared.contains("removed 7 entries"), "{cleared}");
    assert_eq!(packs(&cli), [] as [std::path::PathBuf; 0]);
    assert!(cli.stdout(&["cache", "info"]).contains("0 entries"));
}

// With `DEADHEAD_DEBUG` set, an entry the cache could not read back is reported on stderr;
// without it the run is as quiet as a cold one.
#[test]
fn cli_reports_a_corrupt_entry_only_under_debug() {
    let corpus = cached_corpus();
    let cli = Cli::new();
    let args = ["check", "--format", "json", s(corpus.path())];
    let cold = cli.run(&args);
    let corrupt = |cli: &Cli| {
        for pack in packs(cli) {
            fs::write(pack, b"garbage").unwrap();
        }
    };
    corrupt(&cli);
    let quiet = cli.run(&args);
    assert_eq!(quiet.stdout, cold.stdout);
    assert_eq!(quiet.stderr, cold.stderr);
    corrupt(&cli);
    let mut command = Command::new(env!("CARGO_BIN_EXE_deadhead"));
    let loud = command
        .env("HOME", cli.home.path())
        .env("XDG_CONFIG_HOME", cli.home.path())
        .env("DEADHEAD_CACHE_DIR", cli.home.path().join("cache"))
        .env("DEADHEAD_DEBUG", "1")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(loud.stdout, cold.stdout);
    let stderr = String::from_utf8_lossy(&loud.stderr);
    assert_eq!(stderr.matches("digest cache entry").count(), 3, "{stderr}");
}

/// The stdout of a `deadhead` server run with `args` on the client messages `input`, after
/// checking it exited cleanly.
fn serve_session(cli: &Cli, args: &[&str], input: String) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_deadhead"))
        .env("HOME", cli.home.path())
        .env("XDG_CONFIG_HOME", cli.home.path())
        .env("DEADHEAD_CACHE_DIR", cli.home.path().join("cache"))
        .env("DEADHEAD_TRUST_STORE", cli.home.path().join("trust.toml"))
        .env_remove("DEADHEAD_TRUST_REPO")
        .args(args)
        .write_stdin(input)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `messages` framed as LSP base-protocol messages, one after another.
fn lsp_frames(messages: &[serde_json::Value]) -> String {
    let mut out = String::new();
    for m in messages {
        let body = m.to_string();
        let _ = write!(out, "Content-Length: {}\r\n\r\n{body}", body.len());
    }
    out
}

// `deadhead lsp` speaks the protocol on stdio: it answers initialize, publishes the first
// update's diagnostics, and exits cleanly on shutdown and exit.
#[test]
fn cli_lsp_serves_a_session_on_stdio() {
    let cli = Cli::new();
    let root = TempDir::new().unwrap();
    let root = dunce::canonicalize(root.path()).unwrap();
    fs::write(root.join("b.jl"), "function g()\nend\n").unwrap();
    let uri = deadhead_lsp::path_to_uri(&root).as_str().to_owned();
    let input = lsp_frames(&[
        serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "capabilities": {},
            "workspaceFolders": [{ "uri": uri, "name": "w" }],
            "initializationOptions": { "watch": false, "debounceMs": 0 },
        }}),
        serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "deadhead/graph",
            "params": { "view": "coupling" } }),
        serde_json::json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown" }),
        serde_json::json!({ "jsonrpc": "2.0", "method": "exit" }),
    ]);
    let stdout = serve_session(&cli, &["lsp"], input);
    assert!(stdout.contains("\"textDocumentSync\""), "{stdout}");
    assert!(stdout.contains("empty_body"), "{stdout}");
    assert!(stdout.contains("flowchart"), "{stdout}");
}

// `deadhead mcp` speaks MCP on stdio: it answers initialize and a `check` call over the root
// it is given, and exits cleanly when the client closes stdin.
#[test]
fn cli_mcp_serves_a_session_on_stdio() {
    let cli = Cli::new();
    let root = TempDir::new().unwrap();
    let root = dunce::canonicalize(root.path()).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/b.jl"), "function g()\nend\n").unwrap();
    let messages = [
        serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "0" },
        }}),
        serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "check", "arguments": { "paths": ["src"] },
        }}),
    ];
    let lines: Vec<String> = messages.iter().map(ToString::to_string).collect();
    let input = lines.join("\n") + "\n";
    let stdout = serve_session(&cli, &["mcp", "--root", s(&root)], input);
    let replies: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let init = replies.iter().find(|r| r["id"] == 1).unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "deadhead", "{stdout}");
    let check = replies.iter().find(|r| r["id"] == 2).unwrap();
    let json = check["result"]["content"][1]["text"].as_str().unwrap();
    let json: serde_json::Value = serde_json::from_str(json).unwrap();
    let findings = &json["findings"];
    assert_eq!(findings[0]["locations"][0]["file"], "src/b.jl", "{stdout}");
    let summary = check["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        summary.contains("explain: src/b.jl:1:empty_body"),
        "{summary}"
    );
}

// A root `deadhead mcp` cannot serve stops it with the cause printed once, not once in the
// message and again as its source.
#[test]
fn cli_mcp_names_why_a_root_cannot_be_served_once() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("missing");
    let out = Cli::new().run(&["mcp", "--root", s(&root)]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("cannot serve"), "{stderr}");
    let cause = fs::metadata(&root).unwrap_err().to_string();
    assert_eq!(stderr.matches(&cause).count(), 1, "{stderr}");
}

/// `#in_call? @node`: some strict ancestor of the node is a call.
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

/// A repository whose pattern rule `arg_name` calls the Lua predicate `#in_call?`, with a
/// fixture for it and `src/a.jl` holding one call.
fn predicate_repo() -> (TempDir, std::path::PathBuf) {
    let (tmp, root, _) = gitrepo();
    let pdir = root.join(".deadhead/patterns");
    fs::create_dir_all(pdir.join("tests")).unwrap();
    fs::create_dir_all(root.join("lint")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("lint/in_call.lua"), IN_CALL_LUA).unwrap();
    fs::write(
        root.join(".deadhead.toml"),
        "[patterns.arg_name]\nmessage = \"an identifier inside a call\"\n\
         [scripts.in_call]\nscript = \"lint/in_call.lua\"\nstage = \"predicate\"\n",
    )
    .unwrap();
    fs::write(
        pdir.join("julia.patterns.scm"),
        "((identifier) @arg_name (#in_call? @arg_name \"call_expression\"))\n",
    )
    .unwrap();
    fs::write(
        pdir.join("tests/julia.jl"),
        "x = 1\ng(y) # deadhead-expect: arg_name\n",
    )
    .unwrap();
    fs::write(root.join("src/a.jl"), "x = 1\nh(x)\n").unwrap();
    commit_all(&root, "init");
    (tmp, root)
}

// A Lua predicate runs in `patterns test` and in `check` once the repository is trusted. An
// untrusted one runs in neither: its rule is named as skipped, never passed or failed.
#[test]
fn cli_runs_lua_predicates_in_pattern_rules() {
    let (_tmp, root) = predicate_repo();
    let src = root.join("src");

    let untrusted = Cli::new();
    let out = untrusted.run(&["patterns", "test", s(&root)]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("rule `arg_name`"), "{stderr}");
    assert!(stderr.contains("`#in_call?`"), "{stderr}");
    let out = untrusted.run(&["check", "--format", "json", s(&src)]);
    assert!(out.status.success());
    let doc = json_doc(&out.stdout);
    assert_eq!(skipped_rules(&doc), ["arg_name", "in_call"]);
    assert_eq!(
        of_metric(&json_findings(&out.stdout), "arg_name"),
        [] as [&serde_json::Value; 0]
    );

    let cli = Cli::trusting(&root);
    let out = cli.run(&["patterns", "test", s(&root)]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(text, "Pattern rules match their fixtures.\n");
    let out = cli.run(&["check", "--format", "json", s(&src)]);
    assert!(String::from_utf8_lossy(&out.stderr).is_empty());
    let found = json_findings(&out.stdout);
    let lines: Vec<_> = of_metric(&found, "arg_name")
        .iter()
        .map(|f| f["locations"][0]["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [2, 2]);
    let out = Cli::new().run_with(&["patterns", "test", s(&root)], Some("1"));
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stderr).contains("ran without recorded trust"));
}

// A predicate script that raises fails `check`, naming the predicate, its script and the
// file it was testing.
#[test]
fn cli_fails_on_a_raising_lua_predicate() {
    let (_tmp, root) = predicate_repo();
    fs::write(
        root.join("lint/in_call.lua"),
        "local M = { layout = 3 }\nfunction M.test() error('broken walk') end\nreturn M\n",
    )
    .unwrap();
    let out = Cli::new().run(&["check", "--trust-repo", s(&root.join("src"))]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    for part in ["`#in_call?`", "lint/in_call.lua", "a.jl", "broken walk"] {
        assert!(stderr.contains(part), "{part:?} missing from {stderr}");
    }
}

/// Every span a scan with a clone cluster opens, as `--timings` labels them.
const PHASES: &[&str] = &[
    "prepare_scan",
    "config",
    "walk",
    "compile",
    "digest",
    "read",
    "cache_load",
    "parse",
    "flatten",
    "queries",
    "bindings",
    "drop_tree",
    "subtrees",
    "measure",
    "suppressions",
    "cache_store",
    "reference_indices",
    "baseline",
    "file_findings",
    "symbols",
    "linkage",
    "unit_graph",
    "communities",
    "within_adjacency",
    "within_communities",
    "file_graph",
    "module_placement",
    "exact_clones",
    "near_clones",
    "clone_units",
    "near_pairs",
    "duplicate",
    "near_duplicate",
    "reimplementation",
    "library_duplicate",
    "library_near_duplicate",
    "unnatural",
    "low_cohesion",
    "misplaced",
    "distant_definition",
    "scattered",
    "unreferenced",
    "split_audience",
    "incoherent_package",
    "divisible_package",
    "back_edge",
    "dependency_cycle",
    "hub",
    "unmatched_patterns",
    "sort",
    "render",
    "cache_publish",
    "cache_evict",
    "total",
];

// `--timings` prints one row per scan phase to stderr and leaves stdout as it was.
#[test]
fn cli_timings_name_every_phase() {
    let cli = Cli::new();
    let twin = modsrc(&["d(1)"], &deepfn("d"));
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("a.jl"), &twin).unwrap();
    fs::write(
        dir.path().join("b.jl"),
        twin.replace("module M", "module N"),
    )
    .unwrap();
    let plain = cli.run(&["check", "--no-cache", "--format=json", s(dir.path())]);
    let out = cli.run(&["check", "--timings", "--format=json", s(dir.path())]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, plain.stdout);
    let stderr = String::from_utf8(out.stderr).unwrap();
    let labels: Vec<&str> = stderr
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    for phase in PHASES {
        assert!(labels.contains(phase), "{phase} missing from\n{stderr}");
    }
}

// `DEADHEAD_TRACE` writes a Chrome trace naming the same phases.
#[test]
fn cli_trace_writes_a_chrome_trace() {
    let dir = dir_with("f.jl", &guards("f", 3));
    let trace = dir.path().join("trace.json");
    let out = Command::new(env!("CARGO_BIN_EXE_deadhead"))
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", dir.path())
        .env("DEADHEAD_CACHE_DIR", dir.path().join("cache"))
        .env("DEADHEAD_TRACE", &trace)
        .args(["check", "--no-cache", s(&dir.path().join("f.jl"))])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let events: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&trace).unwrap()).unwrap();
    let names: Vec<&str> = events
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    for phase in ["digest", "near_duplicate", "render"] {
        assert!(names.contains(&phase), "{phase} missing from {names:?}");
    }
}

// `check . src` reaches `src/a.py` as `./src/a.py` and as `src/a.py`; one file is measured
// once, not weighed twice in the baseline nor reported as its own clone.
#[test]
fn cli_overlapping_roots_measure_a_file_once() {
    let dir = TempDir::new().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    let body = "def f(xs):\n    total = 0\n    for x in xs:\n        if x > 0:\n            total += x * 2\n        else:\n            total -= x\n    return total\n";
    fs::write(dir.path().join("src/a.py"), body).unwrap();
    let cli = Cli::new();
    let run = |args: &[&str]| {
        let out = cli.run_in(dir.path(), args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let both = run(&["check", "--no-cache", ".", "src"]);
    assert!(!both.contains("duplicate"), "{both}");
    assert_eq!(both, run(&["check", "--no-cache", "."]));
}
