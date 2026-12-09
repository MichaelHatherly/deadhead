//! Pattern-query predicates written in Lua, read against the built-in predicates they
//! mirror.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{
    Analysis, AnalyzeError, AnalyzeRequest, AnalyzeWarning, Config, ConfigChoice,
    PredicateRegistry, analyze, check_patterns, script_predicates,
};
use deadhead_grammars::Registry;
use deadhead_lua::{LuaHost, Trust, TrustStore};
use tempfile::TempDir;

/// `#no_descendant? @node kind...`: no node strictly below the captured one is one of the
/// kinds, as the built-in `#not-has-descendant?` reads it.
const NO_DESCENDANT: &str = r##"
local M = { layout = 3 }
function M.test(t, n, ...)
  if n == nil then return false end
  local kinds = {}
  for i = 1, select("#", ...) do kinds[select(i, ...)] = true end
  for id = n + 1, t:subtree_end(n) - 1 do
    if kinds[t:kind(id)] then return false end
  end
  return true
end
return M
"##;

/// `#above? @node kind...`: some strict ancestor is one of the kinds, as the built-in
/// `#has-ancestor?` reads it.
const ABOVE: &str = r##"
local M = { layout = 3 }
function M.test(t, n, ...)
  if n == nil then return false end
  local kinds = {}
  for i = 1, select("#", ...) do kinds[select(i, ...)] = true end
  local p = t:parent(n)
  while p ~= nil do
    if kinds[t:kind(p)] then return true end
    p = t:parent(p)
  end
  return false
end
return M
"##;

fn corpus(lang: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../deadhead-grammars/tests/fixtures/corpus")
        .join(lang)
}

fn builtin_patterns() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-grammars/tests/fixtures/patterns")
}

/// A project root: `.deadhead.toml` declaring `toml`, the scripts `scripts` under `lint/`,
/// and `queries` as `<lang>.patterns.scm` under `patterns/`.
fn project(toml: &str, scripts: &[(&str, &str)], queries: &[(&str, &str)]) -> TempDir {
    let root = TempDir::new().unwrap();
    fs::create_dir_all(root.path().join("lint")).unwrap();
    fs::create_dir_all(root.path().join("patterns")).unwrap();
    fs::write(root.path().join(".deadhead.toml"), toml).unwrap();
    for (name, text) in scripts {
        fs::write(root.path().join("lint").join(name), text).unwrap();
    }
    for (lang, text) in queries {
        let file = root.path().join(format!("patterns/{lang}.patterns.scm"));
        fs::write(file, text).unwrap();
    }
    root
}

fn config(root: &Path) -> Config {
    let origin = root.join(".deadhead.toml");
    let text = fs::read_to_string(&origin).unwrap();
    Config::from_toml(&text, &origin).unwrap().config
}

/// A host trusting `root`'s scripts when `trusted`, by reading its config as the
/// user-global one, and trusting nothing otherwise.
fn host(root: &Path, trusted: bool) -> LuaHost {
    let global = trusted.then(|| root.join(".deadhead.toml"));
    LuaHost::new(Trust::new(TrustStore::default(), global))
}

fn try_scan(
    root: &Path,
    dirs: &[PathBuf],
    trusted: bool,
    threads: Option<usize>,
) -> Result<Analysis, AnalyzeError> {
    let host = host(root, trusted);
    let request = AnalyzeRequest {
        config: ConfigChoice::Given(config(root)),
        pattern_dirs: Some(vec![root.join("patterns")]),
        scripts: Some(&host),
        threads,
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(dirs.to_vec())
        }
    };
    analyze(&request, &Registry::new())
}

fn scan(root: &Path, dirs: &[PathBuf], trusted: bool) -> Analysis {
    try_scan(root, dirs, trusted, None).unwrap()
}

/// Every `(file, line)` rule `rule` reported.
fn sites(analysis: &Analysis, rule: &str) -> BTreeSet<(String, usize)> {
    analysis
        .findings
        .iter()
        .filter(|f| f.metric == rule)
        .map(|f| (f.locations[0].file.clone(), f.locations[0].line))
        .collect()
}

const DECLARED: &str = "[patterns.hit]\nmessage = \"m\"\n\
     [scripts.no_descendant]\nscript = \"lint/no_descendant.lua\"\nstage = \"predicate\"\n\
     [scripts.above]\nscript = \"lint/above.lua\"\nstage = \"predicate\"\n";

const SCRIPTS: [(&str, &str); 2] = [("no_descendant.lua", NO_DESCENDANT), ("above.lua", ABOVE)];

// The bundled swallowed-handler rule, realised in seven grammars with the built-in
// `#not-has-descendant?`, reports the same handlers when the predicate is the Lua one.
#[test]
fn a_lua_predicate_agrees_with_the_builtin_it_mirrors() {
    let mut compared = 0;
    for entry in fs::read_dir(builtin_patterns()).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let lang = file.strip_suffix(".patterns.scm").unwrap().to_owned();
        let builtin = fs::read_to_string(&path)
            .unwrap()
            .replace("swallowed_handler", "hit");
        let scripted = builtin.replace("#not-has-descendant?", "#no_descendant?");
        assert_ne!(builtin, scripted, "{lang}");
        let dirs = [corpus(&lang)];
        let a = scan(
            project(DECLARED, &SCRIPTS, &[(&lang, &builtin)]).path(),
            &dirs,
            true,
        );
        let b = scan(
            project(DECLARED, &SCRIPTS, &[(&lang, &scripted)]).path(),
            &dirs,
            true,
        );
        let expected = sites(&a, "hit");
        assert!(
            !expected.is_empty(),
            "{lang}: the builtin rule matched nothing"
        );
        assert_eq!(sites(&b, "hit"), expected, "{lang}");
        compared += 1;
    }
    assert_eq!(compared, 7);
}

#[test]
fn a_lua_ancestor_walk_agrees_with_has_ancestor() {
    for (lang, call) in [
        ("julia", "call_expression"),
        ("python", "call"),
        ("rust", "call_expression"),
    ] {
        let query = |name: &str| format!("((identifier) @hit (#{name} @hit \"{call}\"))");
        let dirs = [corpus(lang)];
        let builtin = project(DECLARED, &SCRIPTS, &[(lang, &query("has-ancestor?"))]);
        let scripted = project(DECLARED, &SCRIPTS, &[(lang, &query("above?"))]);
        let expected = sites(&scan(builtin.path(), &dirs, true), "hit");
        assert!(expected.len() > 5, "{lang}: {expected:?}");
        assert_eq!(
            sites(&scan(scripted.path(), &dirs, true), "hit"),
            expected,
            "{lang}"
        );
    }
}

// A typo'd name is caught at load and the message lists the script predicates too.
#[test]
fn an_unknown_predicate_name_is_an_error() {
    let root = project(
        DECLARED,
        &SCRIPTS,
        &[("julia", "((identifier) @hit (#no_descendent? @hit \"x\"))")],
    );
    let err = try_scan(root.path(), &[corpus("julia")], true, None)
        .unwrap_err()
        .to_string();
    for part in [
        "unknown predicate `#no_descendent?`",
        "no_descendant?",
        "above?",
    ] {
        assert!(err.contains(part), "{part:?} missing from {err}");
    }
}

// An untrusted predicate never runs. The rule whose query calls it is left out of the scan
// and listed with the predicate's script and reason, beside the predicate itself: matching
// every node or none would both read as a result. A rule in the same file calling no
// untrusted predicate runs as usual.
#[test]
fn an_untrusted_predicate_skips_the_rules_that_call_it() {
    let toml = format!("{DECLARED}[patterns.plain]\nmessage = \"m\"\n");
    let queries = "((catch_clause) @hit (#no_descendant? @hit \"call_expression\"))\n\
                   ((identifier) @plain)\n";
    let root = project(&toml, &SCRIPTS, &[("julia", queries)]);
    let analysis = scan(root.path(), &[corpus("julia")], false);
    assert!(sites(&analysis, "hit").is_empty());
    assert!(!sites(&analysis, "plain").is_empty());
    assert!(!analysis.findings.unmatched().contains(&"hit".to_owned()));
    let skipped: Vec<_> = analysis
        .findings
        .skipped_scripts()
        .iter()
        .map(|s| (s.rule.as_str(), s.script.clone()))
        .collect();
    let script = |name: &str| root.path().join("lint").join(name);
    assert_eq!(
        skipped,
        [
            ("above", script("above.lua")),
            ("hit", script("no_descendant.lua")),
            ("no_descendant", script("no_descendant.lua")),
        ]
    );
    let hit = &analysis.findings.skipped_scripts()[1];
    assert!(
        hit.reason.contains("`#no_descendant?`") && hit.reason.contains("deadhead trust"),
        "{}",
        hit.reason
    );
    let warned = analysis
        .warnings
        .iter()
        .filter(|w| matches!(w, AnalyzeWarning::SkippedScript(s) if s.rule == "hit"))
        .count();
    assert_eq!(warned, 1);
}

// A rule left out by an untrusted predicate in one grammar is left out in all of them, so
// it never reports from some languages while silently missing in another.
#[test]
fn a_rule_declined_in_one_language_is_declined_in_every_one() {
    let root = project(
        DECLARED,
        &SCRIPTS,
        &[
            (
                "julia",
                "((identifier) @hit (#above? @hit \"call_expression\"))",
            ),
            ("python", "((identifier) @hit)"),
        ],
    );
    let analysis = scan(root.path(), &[corpus("julia"), corpus("python")], false);
    assert!(sites(&analysis, "hit").is_empty());
    let rules: Vec<_> = analysis
        .findings
        .skipped_scripts()
        .iter()
        .map(|s| s.rule.as_str())
        .collect();
    assert_eq!(rules, ["above", "hit", "no_descendant"]);
}

// A predicate script that raises fails the scan, naming the predicate, its script and the
// file it was testing. So does one answering anything but a boolean.
#[test]
fn a_failing_predicate_fails_the_scan() {
    for (body, needle) in [
        ("error('no such kind')", "no such kind"),
        ("return 1", "not a boolean"),
    ] {
        let script =
            format!("local M = {{ layout = 3 }}\nfunction M.test(t, n) {body} end\nreturn M\n");
        let toml = "[patterns.hit]\nmessage = \"m\"\n\
                    [scripts.boom]\nscript = \"lint/boom.lua\"\nstage = \"predicate\"\n";
        let root = project(
            toml,
            &[("boom.lua", &script)],
            &[("julia", "((identifier) @hit (#boom? @hit))")],
        );
        let src = root.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.jl"), "f(x) = x\n").unwrap();
        let err = try_scan(root.path(), &[src], true, None)
            .unwrap_err()
            .to_string();
        for part in ["`#boom?`", "lint/boom.lua", "a.jl", needle] {
            assert!(err.contains(part), "{part:?} missing from {err}");
        }
    }
}

// A script that does not load fails before any file is read, naming the predicate.
#[test]
fn a_predicate_script_without_test_fails_at_load() {
    let toml = "[patterns.hit]\nmessage = \"m\"\n\
                [scripts.empty]\nscript = \"lint/empty.lua\"\nstage = \"predicate\"\n";
    let root = project(
        toml,
        &[("empty.lua", "return { layout = 3 }\n")],
        &[("julia", "((identifier) @hit (#empty? @hit))")],
    );
    let err = try_scan(root.path(), &[corpus("julia")], true, None)
        .unwrap_err()
        .to_string();
    for part in ["`#empty?`", "lint/empty.lua", "test"] {
        assert!(err.contains(part), "{part:?} missing from {err}");
    }
}

#[test]
fn a_predicate_scan_is_the_same_at_any_thread_count() {
    let queries = [
        (
            "julia",
            "((identifier) @hit (#above? @hit \"call_expression\"))",
        ),
        ("python", "((identifier) @hit (#above? @hit \"call\"))"),
    ];
    let root = project(DECLARED, &SCRIPTS, &queries);
    let dirs = [corpus("julia"), corpus("python")];
    let one = try_scan(root.path(), &dirs, true, Some(1)).unwrap();
    let many = try_scan(root.path(), &dirs, true, Some(4)).unwrap();
    assert!(one.findings.iter().any(|f| f.metric == "hit"));
    assert_eq!(one.findings.items(), many.findings.items());
}

// `deadhead patterns test` reads the same registry: a Lua predicate passes its fixture, and a
// rule calling a declined one is listed rather than failing every marker.
#[test]
fn pattern_fixtures_run_lua_predicates() {
    let root = project(
        DECLARED,
        &SCRIPTS,
        &[(
            "julia",
            "((identifier) @hit (#above? @hit \"call_expression\"))",
        )],
    );
    let tests = root.path().join("patterns/tests");
    fs::create_dir_all(&tests).unwrap();
    fs::write(
        tests.join("julia.jl"),
        "x = 1\nf(y) # deadhead-expect: hit\n",
    )
    .unwrap();
    let config = config(root.path());
    let dirs = [root.path().join("patterns")];
    for (trusted, failures, skipped) in [(true, 0, 0), (false, 0, 1)] {
        let host = host(root.path(), trusted);
        let base = PredicateRegistry::builtin();
        let registry = script_predicates(&config, Some(&host), &base)
            .unwrap()
            .registry;
        let tested = check_patterns(&config, &dirs, &Registry::new(), &registry).unwrap();
        assert_eq!(tested.failures.len(), failures, "{:?}", tested.failures);
        assert_eq!(tested.skipped.len(), skipped, "{:?}", tested.skipped);
    }
    fs::write(
        tests.join("julia.jl"),
        "x = 1 # deadhead-expect: hit\nf(y)\n",
    )
    .unwrap();
    let host = host(root.path(), true);
    let base = PredicateRegistry::builtin();
    let registry = script_predicates(&config, Some(&host), &base)
        .unwrap()
        .registry;
    let tested = check_patterns(&config, &dirs, &Registry::new(), &registry).unwrap();
    assert_eq!(tested.failures.len(), 2, "{:?}", tested.failures);
}
