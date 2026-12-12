//! Scripted corpus passes run through LuaJIT, read against what the Rust side computes over
//! the same corpus.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use deadhead_core::{
    Analysis, AnalyzeRequest, Band, CompiledLanguage, Config, ConfigChoice, CorpusCx, FileDigest,
    GrammarSource, Measure, PassReading, PassSite, Rule, RuleKind, ScanRules, ScriptPass,
    ScriptStage, analyze, builtin_rules, digest_file, floor_keys, high_floor, line_of, ratchet,
};
use deadhead_grammars::Registry;
use deadhead_lua::{LuaHost, LuaPass, Script, Trust, TrustStore, call_corpus};
use tempfile::TempDir;

use crate::support::{core_sample, spec};

const SCALAR: RuleKind = RuleKind::Scalar { band: (1, 2) };

/// Counts the distinct files depending on each file, from the file graph.
const FAN_IN: &str = r"
local M = { layout = 3 }
function M.run(c)
  local fan_in = {}
  for k = 0, c:file_edge_count() - 1 do
    local _, dst = c:file_edge(k)
    fan_in[dst] = (fan_in[dst] or 0) + 1
  end
  local out = {}
  for f = 0, c:file_count() - 1 do
    if fan_in[f] then
      out[#out + 1] = { file = f, line = 1, value = fan_in[f], label = c:path(f) }
    end
  end
  return out
end
return M
";

/// A sample of `deadhead-core`'s source and the Rust flag fixture, digested under the built-in
/// rules: a corpus with cross-file references, units and measures of both kinds, flag hits
/// included whatever the source happens to hold.
fn core_corpus() -> (Vec<FileDigest>, Vec<Arc<dyn Rule>>) {
    let rust = Registry::new().language("rust").unwrap().clone();
    let language = CompiledLanguage::new(rust).unwrap();
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let mut paths = core_sample();
    paths.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../deadhead-grammars/tests/fixtures/corpus/rust/flags.rs"),
    );
    paths.sort();
    let files = paths
        .iter()
        .map(|p| {
            digest_file(
                &language,
                ScanRules::measuring(&rules),
                p,
                &fs::read(p).unwrap(),
            )
            .unwrap()
        })
        .collect();
    (files, rules)
}

// A pass reading fan-in off the file graph agrees with the same count taken in Rust.
#[test]
fn a_lua_fan_in_pass_agrees_with_rust() {
    let (files, rules) = core_corpus();
    let config = Config::default();
    let cx = CorpusCx::new(&files, &config, &rules);
    let pass = LuaPass::load(&spec("fan_in", SCALAR, ScriptStage::Corpus, FAN_IN)).unwrap();
    let got = pass.read(&cx).unwrap();

    let mut fan_in = vec![0; files.len()];
    for &(_, dst) in cx.file_graph().edges.keys() {
        fan_in[dst] += 1;
    }
    let expected: Vec<PassReading> = fan_in
        .iter()
        .enumerate()
        .filter(|&(_, &v)| v > 0)
        .map(|(f, &v)| PassReading {
            value: Some(v),
            sites: vec![PassSite {
                file: f,
                line: 1,
                unit: String::new(),
                label: files[f].path().to_string_lossy().into_owned(),
            }],
        })
        .collect();
    assert!(expected.len() > 10, "the corpus has too few edges to test");
    assert_eq!(got, expected);
}

/// Dumps every part of the corpus view as lines of text, for comparing with Rust's.
const DUMP: &str = r#"
local M = { layout = 3 }
local function opt(v) if v == nil then return "-" end return tostring(v) end
function M.dump(c)
  local out = {}
  local function put(...) out[#out + 1] = table.concat({ ... }, " ") end
  for f = 0, c:file_count() - 1 do
    local first, stop = c:file_units(f)
    put("file", c:path(f), c:language(f), first, stop)
  end
  for u = 0, c:unit_count() - 1 do
    put("unit", c:unit_file(u), c:unit_line(u), c:unit_name(u), tostring(c:is_callable(u)),
      opt(c:unit_node(u)), c:value("function_length", u))
  end
  for f = 0, c:file_count() - 1 do
    for n in c:hits("FLAG", f) do put("hit", f, n) end
  end
  for n = 0, c:node_count() - 1 do put("node", c:node_unit(n), c:community(n)) end
  local weights = {}
  for k = 0, c:edge_count() - 1 do
    local a, b, w = c:edge(k)
    put("edge", a, b)
    weights[#weights + 1] = w
  end
  for k = 0, c:within_count() - 1 do
    local a, b, w = c:within_edge(k)
    put("within", a, b)
    weights[#weights + 1] = w
  end
  for k = 0, c:file_edge_count() - 1 do put("file_edge", c:file_edge(k)) end
  for k = 0, c:def_count() - 1 do
    local file, node, line, unit = c:def(k)
    put("def", file, node, line, opt(unit), c:def_name(k))
  end
  for k = 0, c:ref_count() - 1 do
    local file, node, unit = c:ref(k)
    local cands = {}
    for j = 0, c:candidate_count(k) - 1 do cands[#cands + 1] = c:candidate(k, j) end
    put("ref", file, node, opt(unit), table.concat(cands, ","))
  end
  return out, weights
end
return M
"#;

/// The first flag rule with a hit in the corpus.
fn flag_rule<'c>(cx: &'c CorpusCx<'_>) -> &'c str {
    let k = (0..cx.rules.len())
        .find(|&k| {
            cx.files
                .iter()
                .any(|f| matches!(&f.measures()[k], Measure::Hits(h) if !h.is_empty()))
        })
        .expect("some flag fires in the corpus");
    cx.rules[k].name()
}

/// The lines [`DUMP`] should print and the edge weights it should return, read off the Rust
/// structures.
fn rust_dump(cx: &CorpusCx<'_>) -> (Vec<String>, Vec<f64>) {
    let offsets = unit_offsets(cx);
    let mut out = file_lines(cx, &offsets);
    out.extend(unit_lines(cx));
    out.extend(hit_lines(cx));
    out.extend(node_lines(cx, &offsets));
    let (edges, weights) = edge_lines(cx);
    out.extend(edges);
    out.extend(file_edge_lines(cx));
    out.extend(def_lines(cx, &offsets));
    out.extend(ref_lines(cx, &offsets));
    (out, weights)
}

/// The corpus id of each file's first unit, then one past the last unit.
fn unit_offsets(cx: &CorpusCx<'_>) -> Vec<usize> {
    let mut offsets = vec![0];
    for f in cx.files {
        offsets.push(offsets.last().unwrap() + f.view().units().len());
    }
    offsets
}

fn file_lines(cx: &CorpusCx<'_>, offsets: &[usize]) -> Vec<String> {
    cx.files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let path = f.path().to_string_lossy();
            let (first, stop) = (offsets[i], offsets[i + 1]);
            format!("file {path} {} {first} {stop}", f.language())
        })
        .collect()
}

fn unit_lines(cx: &CorpusCx<'_>) -> Vec<String> {
    let graph = cx.unit_graph();
    let length = cx.rules.iter().position(|r| r.name() == "function_length");
    let mut out = Vec::new();
    for (i, f) in cx.files.iter().enumerate() {
        let view = f.view();
        for (u, unit) in view.units().iter().enumerate() {
            let node = graph.node(i, u).map_or("-".to_owned(), |n| n.to_string());
            let Measure::Units(values) = &f.measures()[length.unwrap()] else {
                panic!("function_length is a scalar");
            };
            out.push(format!(
                "unit {i} {} {} {} {node} {}",
                line_of(view.flat, unit.node()),
                view.unit_name(unit),
                view.is_callable(unit),
                values[u],
            ));
        }
    }
    out
}

fn hit_lines(cx: &CorpusCx<'_>) -> Vec<String> {
    let flag = cx.rules.iter().position(|r| r.name() == flag_rule(cx));
    let mut out = Vec::new();
    for (i, f) in cx.files.iter().enumerate() {
        let Measure::Hits(hits) = &f.measures()[flag.unwrap()] else {
            panic!("{} is a flag", flag_rule(cx));
        };
        out.extend(hits.iter().map(|n| format!("hit {i} {}", n.get())));
    }
    out
}

fn node_lines(cx: &CorpusCx<'_>, offsets: &[usize]) -> Vec<String> {
    let communities = cx.communities();
    cx.unit_graph()
        .units
        .iter()
        .enumerate()
        .map(|(n, unit)| {
            let u = offsets[unit.file] + unit.unit;
            format!("node {u} {}", communities[n])
        })
        .collect()
}

/// The unit graph's edges, then its within-file edges, with their weights in the same order.
fn edge_lines(cx: &CorpusCx<'_>) -> (Vec<String>, Vec<f64>) {
    let graph = cx.unit_graph();
    let mut out = Vec::new();
    let mut weights = Vec::new();
    for (name, edges) in [("edge", &graph.edges), ("within", &graph.within_edges)] {
        for (&(a, b), &w) in edges {
            out.push(format!("{name} {a} {b}"));
            weights.push(w);
        }
    }
    (out, weights)
}

fn file_edge_lines(cx: &CorpusCx<'_>) -> Vec<String> {
    cx.file_graph()
        .edges
        .iter()
        .map(|(&(a, b), e)| format!("file_edge {a} {b} {}", e.weight))
        .collect()
}

fn def_lines(cx: &CorpusCx<'_>, offsets: &[usize]) -> Vec<String> {
    cx.symbols()
        .defs
        .iter()
        .map(|d| {
            let unit = d
                .unit
                .map_or("-".to_owned(), |u| (offsets[d.file] + u).to_string());
            let (file, node, line, name) = (d.file, d.id.get(), d.line, &d.name);
            format!("def {file} {node} {line} {unit} {name}")
        })
        .collect()
}

fn ref_lines(cx: &CorpusCx<'_>, offsets: &[usize]) -> Vec<String> {
    cx.linkage()
        .references
        .iter()
        .map(|r| {
            let unit = r
                .reference
                .unit
                .map_or("-".to_owned(), |u| (offsets[r.file] + u).to_string());
            let cands: Vec<_> = r.candidates.iter().map(ToString::to_string).collect();
            let (file, node) = (r.file, r.reference.id.get());
            format!("ref {file} {node} {unit} {}", cands.join(","))
        })
        .collect()
}

// Every part of the corpus view reads what the Rust structures hold: files and their unit
// ranges, units with a scalar measure, a flag's hits, the unit graph with its communities,
// the file graph, and the resolution's definitions and references.
#[test]
fn the_corpus_view_reads_every_part_as_rust_holds_it() {
    let (files, rules) = core_corpus();
    let config = Config::default();
    let cx = CorpusCx::new(&files, &config, &rules);
    let script = Script::new("dump.lua", DUMP.replace("FLAG", flag_rule(&cx)));
    let (got, got_weights): (Vec<String>, Vec<f64>) = call_corpus(&script, "dump", &cx).unwrap();
    let (expected, weights) = rust_dump(&cx);
    for part in ["edge ", "within ", "file_edge ", "ref ", "hit "] {
        assert!(expected.iter().any(|l| l.starts_with(part)), "no {part}");
    }
    assert_eq!(got.len(), expected.len());
    for (g, e) in got.iter().zip(&expected) {
        assert_eq!(g, e);
    }
    assert_eq!(got_weights, weights);
}

/// Keeps the corpus and a tree past the call, and opens trees in turn.
const KEEP: &str = r#"
local M = { layout = 3 }
function M.keep(c)
  M.corpus = c
  local first = c:tree(0)
  local count = first:count()
  local second = c:tree(1)
  local ok, err = pcall(first.count, first)
  assert(not ok and err:find("after its callback returned"), err)
  M.tree = second
  return { count, second:count() }
end
function M.corpus_later() return M.corpus:file_count() end
function M.tree_later() return M.tree:count() end
return M
"#;

// A file's tree opens from the corpus and goes stale once the next one opens; the corpus
// and its last tree go stale once the pass returns, so a kept one errors instead of reading
// freed memory.
#[test]
fn a_kept_corpus_or_tree_errors_after_its_pass_returns() {
    let (files, rules) = core_corpus();
    let config = Config::default();
    let cx = CorpusCx::new(&files, &config, &rules);
    let script = Script::new("keep.lua", KEEP);
    let counts: Vec<usize> = call_corpus(&script, "keep", &cx).unwrap();
    assert_eq!(
        counts,
        [files[0].tree().node_count(), files[1].tree().node_count()]
    );
    for function in ["corpus_later", "tree_later"] {
        let err = call_corpus::<usize>(&script, function, &cx).unwrap_err();
        assert!(
            err.to_string().contains("after its callback returned"),
            "{function}: {err}"
        );
    }
}

/// Writes to the corpus object and an iterator's state, then reads through them.
const TAMPER: &str = r#"
local M = { layout = 3 }
function M.forged_rule(c)
  c.rules = { forged = 1e6 }
  return c:value("forged", 0)
end
function M.forged_load(c)
  c.loaded = { units = true }
  return { c:file_units(1) }
end
function M.hit_state(c)
  local f, s = c:hits("FLAG", 0)
  s.i, s.stop = I, STOP or s.stop
  return f(s)
end
return M
"#;

// The corpus object and an iterator's state table are the script's to write, so neither
// may decide which memory a reader touches.
#[test]
fn a_tampered_corpus_object_reads_only_inside_its_columns() {
    let (files, rules) = core_corpus();
    let config = Config::default();
    let cx = CorpusCx::new(&files, &config, &rules);
    let script = Script::new("tamper.lua", TAMPER.replace("FLAG", flag_rule(&cx)));
    let err = call_corpus::<f64>(&script, "forged_rule", &cx).unwrap_err();
    assert!(err.to_string().contains("no active rule forged"), "{err}");
    let first = files[0].view().units().len();
    let range: Vec<usize> = call_corpus(&script, "forged_load", &cx).unwrap();
    assert_eq!(range, [first, first + files[1].view().units().len()]);
    for (i, stop) in [("-1", "nil"), ("1e9", "2e9"), ("0/0", "nil")] {
        let source = TAMPER
            .replace("FLAG", flag_rule(&cx))
            .replace("STOP", stop)
            .replace("= I,", &format!("= {i},"));
        let script = Script::new("tamper_hits.lua", source);
        let err = call_corpus::<Option<u32>>(&script, "hit_state", &cx).unwrap_err();
        assert!(err.to_string().contains("out of bounds"), "{i}: {err}");
    }
}

/// A Julia corpus where `b` and `c` call `a`'s helper and `c` calls `b`'s function, so `a`
/// has fan-in 2 and `b` fan-in 1. `c` accepts `fan_in` file-wide.
fn julia_corpus(dir: &Path) {
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write(
        "src/mod.jl",
        "include(\"a.jl\")\ninclude(\"b.jl\")\ninclude(\"c.jl\")\n",
    );
    write("src/a.jl", "helper() = 1\n");
    write("src/b.jl", "f() = helper()\n");
    write("src/c.jl", "g() = helper() + f()\n");
    write("lint/fan_in.lua", FAN_IN);
}

const FAN_IN_TOML: &str = "[scripts.fan_in]\nscript = \"lint/fan_in.lua\"\nstage = \"corpus\"\n\
                           kind = \"scalar\"\nband = [1, 2]\n";

/// A scan of `dir/src` under `toml`, its scripts trusted as a user-global config's are
/// unless `trusted` is false.
fn scan(dir: &Path, toml: &str, trusted: bool, threads: Option<usize>) -> Analysis {
    let origin = dir.join(".deadhead.toml");
    let config = Config::from_toml(toml, &origin).unwrap().config;
    let global = trusted.then_some(origin);
    let host = LuaHost::new(Trust::new(TrustStore::default(), global));
    let request = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        scripts: Some(&host),
        threads,
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.join("src")])
        }
    };
    analyze(&request, &Registry::new()).unwrap()
}

fn fan_in_findings(analysis: &Analysis) -> Vec<(String, Option<i64>, Band, bool)> {
    analysis
        .findings
        .iter()
        .filter(|f| f.metric == "fan_in")
        .map(|f| {
            let file = Path::new(&f.locations[0].file).file_name().unwrap();
            let file = file.to_string_lossy().into_owned();
            (file, f.value, f.absolute, f.suppressed)
        })
        .collect()
}

// A scripted pass's findings are banded under its name, a directive naming it suppresses
// one, and the gate's ratchet reports only the finding a change added: `a` keeps its two
// dependants and `c` gains two.
#[test]
fn a_lua_pass_is_suppressible_and_ratcheted() {
    let dir = TempDir::new().unwrap();
    julia_corpus(dir.path());
    fs::write(
        dir.path().join("src/b.jl"),
        "# deadhead-ignore-file: fan_in\nf() = helper()\n",
    )
    .unwrap();
    let base = scan(dir.path(), FAN_IN_TOML, true, None);
    assert!(base.warnings.is_empty(), "{:?}", base.warnings);
    assert_eq!(
        fan_in_findings(&base),
        [
            ("a.jl".to_owned(), Some(2), Band::High, false),
            ("b.jl".to_owned(), Some(1), Band::Warn, true),
        ]
    );

    fs::write(
        dir.path().join("src/c.jl"),
        "g() = helper() + f()\nh() = 0\n",
    )
    .unwrap();
    fs::write(dir.path().join("src/d.jl"), "k() = h() + g()\n").unwrap();
    fs::write(dir.path().join("src/e.jl"), "m() = h()\n").unwrap();
    fs::write(
        dir.path().join("src/mod.jl"),
        "include(\"a.jl\")\ninclude(\"b.jl\")\ninclude(\"c.jl\")\ninclude(\"d.jl\")\n\
         include(\"e.jl\")\n",
    )
    .unwrap();
    let head = scan(dir.path(), FAN_IN_TOML, true, None);
    let base_keys = floor_keys(&high_floor(&base.findings.active()), dir.path());
    let new = ratchet(&high_floor(&head.findings.active()), &base_keys, dir.path());
    let new: Vec<_> = new
        .iter()
        .filter(|f| f.metric == "fan_in")
        .map(|f| (f.locations[0].file.rsplit('/').next().unwrap(), f.value))
        .collect();
    assert_eq!(new, [("c.jl", Some(2))]);
}

// A pass runs once on one state, so its findings do not depend on the thread count.
#[test]
fn a_lua_pass_reads_the_same_at_any_thread_count() {
    let dir = TempDir::new().unwrap();
    julia_corpus(dir.path());
    let one = scan(dir.path(), FAN_IN_TOML, true, Some(1));
    let four = scan(dir.path(), FAN_IN_TOML, true, Some(4));
    assert_ne!(
        fan_in_findings(&one),
        [] as [(
            std::string::String,
            std::option::Option<i64>,
            deadhead_core::Band,
            bool
        ); 0]
    );
    assert_eq!(one.findings.items(), four.findings.items());
}

// A script that fails while the pass runs fails the scan, naming the pass and its script.
// So does one that fails to load, before any file is read.
#[test]
fn a_failing_lua_pass_names_its_pass_and_script() {
    let dir = TempDir::new().unwrap();
    julia_corpus(dir.path());
    let cases = [
        (
            "local M = { layout = 3 }\nfunction M.run(c) return c.nothing.here end\nreturn M\n",
            "attempt to index",
        ),
        (
            "local M = { layout = 3 }\nfunction M.run(c) return { { file = 0, line = 0 } } end\n\
             return M\n",
            "line",
        ),
        (
            "local M = { layout = 3 }\nfunction M.run(c) return { { file = 0, line = 50, value = 1 } } end\n\
             return M\n",
            "past the end",
        ),
        ("local M = { layout = 3 }\nreturn M\n", "run"),
        ("return {", "expected"),
    ];
    for (source, needle) in cases {
        fs::write(dir.path().join("lint/fan_in.lua"), source).unwrap();
        let origin = dir.path().join(".deadhead.toml");
        let config = Config::from_toml(FAN_IN_TOML, &origin).unwrap().config;
        let host = LuaHost::new(Trust::new(TrustStore::default(), Some(origin)));
        let request = AnalyzeRequest {
            config: ConfigChoice::Given(config),
            scripts: Some(&host),
            ..AnalyzeRequest {
                scripts: Some(LuaHost::builtin()),
                ..AnalyzeRequest::new(vec![dir.path().join("src")])
            }
        };
        let err = analyze(&request, &Registry::new()).unwrap_err().to_string();
        for part in ["`fan_in`", "lint/fan_in.lua", needle] {
            assert!(err.contains(part), "{part:?} missing from {err}");
        }
    }
}

// An untrusted repository pass never runs, not even its chunk's top level, and the scan
// lists it as skipped.
#[test]
fn an_untrusted_lua_pass_is_skipped() {
    let dir = TempDir::new().unwrap();
    julia_corpus(dir.path());
    fs::write(
        dir.path().join("lint/fan_in.lua"),
        format!("error(\"the chunk ran\")\n{FAN_IN}"),
    )
    .unwrap();
    let analysis = scan(dir.path(), FAN_IN_TOML, false, None);
    assert_eq!(
        fan_in_findings(&analysis),
        [] as [(
            std::string::String,
            std::option::Option<i64>,
            deadhead_core::Band,
            bool
        ); 0]
    );
    let skipped = analysis.findings.skipped_scripts();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].rule, "fan_in");
    assert!(skipped[0].reason.contains("not trusted"), "{skipped:?}");
}
