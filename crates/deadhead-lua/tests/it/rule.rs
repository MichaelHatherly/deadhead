//! Scripted rules measured through LuaJIT, read against what the Rust side computes.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use deadhead_core::{
    AnalyzeRequest, Band, CompiledLanguage, ConceptName, Config, ConfigChoice, DigestError, Hosted,
    Measure, NodeId, Rule, RuleError, RuleKind, ScriptHost, ScriptSpec, ScriptStage, UnitScope,
    analyze, digest_file,
};
use deadhead_grammars::Registry;
use deadhead_lua::{LuaHost, LuaRule, Trust, TrustStore};
use tempfile::TempDir;

const SRC: &str = "x = 1\n# BUG here\nfunction f(a)\n    a + 1\nend\ng(b) = b\n";

fn spec(name: &str, kind: RuleKind, scope: UnitScope, source: &str) -> ScriptSpec {
    ScriptSpec {
        name: name.to_owned(),
        kind,
        scope,
        stage: ScriptStage::File,
        path: PathBuf::from(format!("lint/{name}.lua")),
        hash: blake3::hash(source.as_bytes()),
        source: source.into(),
        description: None,
        origin: PathBuf::from(".deadhead.toml"),
    }
}

const SCALAR: RuleKind = RuleKind::Scalar { band: (2, 4) };
const FLAG: RuleKind = RuleKind::Flag {
    severity: Band::Warn,
};

fn julia() -> CompiledLanguage {
    let profile = deadhead_core::GrammarSource::language(&Registry::new(), "julia")
        .unwrap()
        .clone();
    CompiledLanguage::new(profile).unwrap()
}

/// `rule`'s reading of [`SRC`], or the digest error it raised.
fn measure(rule: LuaRule) -> Result<Measure, DigestError> {
    let rules: Vec<Arc<dyn Rule>> = vec![Arc::new(rule)];
    digest_file(
        &julia(),
        &rules,
        &[],
        Path::new("src/m.jl"),
        SRC.as_bytes(),
        0,
    )
    .map(|d| d.measures()[0].clone())
}

fn load(name: &str, kind: RuleKind, scope: UnitScope, source: &str) -> LuaRule {
    LuaRule::load(&spec(name, kind, scope, source)).unwrap()
}

// A scalar returns one value per unit, in the unit order the Rust side holds.
#[test]
fn a_scalar_script_measures_each_unit() {
    let rule = load(
        "unit_nodes",
        SCALAR,
        UnitScope::Any,
        r"
local M = { layout = 3 }
function M.measure(t)
  local out = {}
  for i = 0, t:unit_count() - 1 do
    local n = 0
    for root in t:unit_nodes(i) do n = n + t:subtree_end(root) - root end
    out[#out + 1] = n
  end
  return out
end
return M
",
    );
    let d = digest_file(&julia(), &[], &[], Path::new("m.jl"), SRC.as_bytes(), 0).unwrap();
    let view = d.view();
    let expected: Vec<usize> = view
        .units()
        .iter()
        .map(|u| {
            u.nodes()
                .iter()
                .map(|&n| view.flat.descendants(n).count())
                .sum()
        })
        .collect();
    assert_eq!(expected.len(), 3);
    assert_eq!(measure(rule).unwrap(), Measure::Units(expected));
}

// A callable scalar is never read at top-level code, so whatever the script says there is
// stored as 0, as a built-in's is.
#[test]
fn a_callable_scalar_reads_zero_outside_definitions() {
    let source = r"
local M = { layout = 3 }
function M.measure(t)
  local out = {}
  for i = 1, t:unit_count() do out[i] = 9 end
  return out
end
return M
";
    let rule = load("nine", SCALAR, UnitScope::Callable, source);
    assert_eq!(measure(rule).unwrap(), Measure::Units(vec![0, 9, 9]));
}

// A flag returns node ids, which become its hits.
#[test]
fn a_flag_script_returns_the_nodes_it_fires_at() {
    let rule = load(
        "bug_comment",
        FLAG,
        UnitScope::Any,
        r#"
local M = { layout = 3 }
function M.measure(t)
  local out = {}
  for n in t:nodes("comment") do
    if t:text(n):find("BUG") then out[#out + 1] = n end
  end
  return out
end
return M
"#,
    );
    let d = digest_file(&julia(), &[], &[], Path::new("m.jl"), SRC.as_bytes(), 0).unwrap();
    let view = d.view();
    let expected: Vec<NodeId> = view.index[ConceptName::Comment]
        .nodes()
        .iter()
        .copied()
        .filter(|&n| view.flat.text(n, view.source).contains("BUG"))
        .collect();
    assert_eq!(expected.len(), 1);
    assert_eq!(measure(rule).unwrap(), Measure::Hits(expected));
}

#[test]
fn a_rule_reports_its_scripts_content_hash() {
    let source = "return { layout = 3, measure = function() return {} end }";
    let rule = load("empty", FLAG, UnitScope::Any, source);
    let again = load("empty", FLAG, UnitScope::Any, source);
    let other = load("empty", FLAG, UnitScope::Any, &format!("{source}\n"));
    assert_eq!(rule.script_hash(), again.script_hash());
    assert_ne!(rule.script_hash(), other.script_hash());
    // The bundled modules a script requires are hashed in, so a build changing them never
    // reads a digest cached under the old ones.
    assert_ne!(rule.script_hash(), Some(blake3::hash(source.as_bytes())));
    assert_eq!(rule.name(), "empty");
    assert_eq!(rule.kind(), FLAG);
    // The spec's origin stands in for the user-global config, whose scripts always run.
    let host = LuaHost::new(Trust::new(
        TrustStore::default(),
        Some(PathBuf::from(".deadhead.toml")),
    ));
    let Hosted::Run(rule) = host
        .rule(&spec("empty", FLAG, UnitScope::Any, source))
        .unwrap()
    else {
        panic!("the host skipped a user-global script");
    };
    assert_eq!(rule.name(), "empty");
}

fn assert_names(message: &str, parts: &[&str]) {
    for part in parts {
        assert!(message.contains(part), "{part:?} missing from {message}");
    }
}

// A script that cannot become a rule fails when loaded, before any file, naming the rule
// and the script.
#[test]
fn a_broken_script_fails_to_load() {
    let cases = [
        ("return { layout = 3, measure = ", "lint/broken.lua"),
        ("return { measure = function() return {} end }", "layout"),
        ("return { layout = 3 }", "measure"),
        ("error('boom')", "boom"),
        // Trust covers the declared script's bytes alone, so `require` never reads a file:
        // this one sits at `./lua/flags/empty_body.lua` from the test's working directory.
        (
            "require('lua.flags.empty_body')\nreturn { layout = 3, measure = function() return {} end }",
            "not found",
        ),
    ];
    for (source, needle) in cases {
        let err = LuaRule::load(&spec("broken", FLAG, UnitScope::Any, source)).unwrap_err();
        assert!(matches!(err, RuleError::Script { .. }), "{err}");
        assert_names(&err.to_string(), &["`broken`", "lint/broken.lua", needle]);
    }
}

// A script that fails on a file, or returns what its kind cannot read, stops the digest with
// a message naming the file, the rule and the script.
#[test]
fn a_script_failing_on_a_file_names_the_file_the_rule_and_the_script() {
    let body = |ret: &str| {
        format!("local M = {{ layout = 3 }}\nfunction M.measure(t)\n  {ret}\nend\nreturn M\n")
    };
    let cases = [
        (SCALAR, body("error('no luck')"), "no luck"),
        (SCALAR, body("return { 1 }"), "1 values for 3 units"),
        (SCALAR, body("return { 1, -2, 3 }"), "-2"),
        (SCALAR, body("return { 1, 2.5, 3 }"), "2.5"),
        (FLAG, body("return { t:count() }"), "not a node id"),
        (FLAG, body("return nil"), "lint/bad.lua"),
        (FLAG, body("return { 'x' }"), "lint/bad.lua"),
    ];
    for (kind, source, needle) in cases {
        let rule = load("bad", kind, UnitScope::Any, &source);
        let err = measure(rule).unwrap_err().to_string();
        assert_names(&err, &["src/m.jl", "`bad`", "lint/bad.lua", needle]);
    }
}

/// Keeps the tree it was given where the next script can read it.
const KEEP_TREE: &str = r#"
local flags = require("deadhead.flags")
return { layout = 3, measure = function(t)
  flags.tree = t
  return {}
end }
"#;

/// Fires at the root when it was given the tree `KEEP_TREE` kept.
const SAME_TREE: &str = r#"
local flags = require("deadhead.flags")
return { layout = 3, measure = function(t)
  if t == flags.tree then return { 0 } end
  return {}
end }
"#;

fn hit_count(rules: &[Arc<dyn Rule>], at: usize) -> usize {
    let digest = digest_file(
        &julia(),
        rules,
        &[],
        Path::new("src/m.jl"),
        SRC.as_bytes(),
        0,
    )
    .unwrap();
    match &digest.measures()[at] {
        Measure::Hits(hits) => hits.len(),
        Measure::Units(_) => panic!("a flag"),
    }
}

/// Whether `second` fires after `first` on one file, and on the next file when it runs first.
fn shared(first: &str, second: &str) -> (usize, usize) {
    let first: Arc<dyn Rule> = Arc::new(load("first", FLAG, UnitScope::Any, first));
    let second: Arc<dyn Rule> = Arc::new(load("second", FLAG, UnitScope::Any, second));
    let same_file = hit_count(&[Arc::clone(&first), Arc::clone(&second)], 1);
    let next_file = hit_count(&[second, first], 0);
    (same_file, next_file)
}

// The scripts measuring one file get one tree, and a later file another.
#[test]
fn scripts_measuring_one_file_share_its_tree() {
    assert_eq!(shared(KEEP_TREE, SAME_TREE), (1, 0));
}

/// Stores the file's reference positions where the next script can read them.
const KEEP_USES: &str = r#"
local flags = require("deadhead.flags")
return { layout = 3, measure = function(t)
  flags.probe = flags.reference_positions(t)
  return {}
end }
"#;

/// Fires at the root when the file's reference positions are the table `KEEP_USES` kept.
const SAME_USES: &str = r#"
local flags = require("deadhead.flags")
return { layout = 3, measure = function(t)
  if flags.reference_positions(t) == flags.probe then return { 0 } end
  return {}
end }
"#;

// The scripts measuring one file share what the bundled helpers build for it, and a later
// file never reads what an earlier one built.
#[test]
fn scripts_measuring_one_file_share_its_reference_positions() {
    assert_eq!(shared(KEEP_USES, SAME_USES), (1, 0));
}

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

// Each worker thread keeps its own Lua state, and a scan's findings from per-file scalar
// and flag scripts are the same whatever the thread count.
#[test]
fn per_file_scripts_read_the_same_at_any_thread_count() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("lint")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("lint/decisions.lua"), DECISIONS_LUA).unwrap();
    fs::write(root.join("lint/todo.lua"), TODO_LUA).unwrap();
    for i in 0..16 {
        let mut guards = String::new();
        for g in 1..=i % 5 + 1 {
            writeln!(guards, "    if x > {g}\n        return {g}\n    end").unwrap();
        }
        let text = format!("# TODO {i}\nfunction f{i}(x)\n{guards}    return 0\nend\n");
        fs::write(root.join(format!("src/f{i:02}.jl")), text).unwrap();
    }
    let origin = root.join(".deadhead.toml");
    let config = Config::from_toml(SCRIPTS_TOML, &origin).unwrap().config;
    let host = LuaHost::new(Trust::new(TrustStore::default(), Some(origin)));
    let scan = |threads: usize| {
        let request = AnalyzeRequest {
            config: ConfigChoice::Given(config.clone()),
            scripts: Some(&host),
            threads: Some(threads),
            ..AnalyzeRequest::new(vec![root.join("src")])
        };
        analyze(&request, &Registry::new()).unwrap()
    };
    let one = scan(1);
    let count = |metric: &str| one.findings.iter().filter(|f| f.metric == metric).count();
    assert_eq!(count("todo_left"), 16);
    assert!(count("decisions") > 0);
    for threads in [2, 8] {
        assert_eq!(
            scan(threads).findings.items(),
            one.findings.items(),
            "{threads} threads"
        );
    }
}
