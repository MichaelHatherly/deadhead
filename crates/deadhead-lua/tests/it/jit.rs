//! The walks `deadhead.tree` offers must compile: a walker that aborts its trace runs in the
//! interpreter, several times slower, and nothing else would notice.
//!
//! Some aborts are the trace selector at work and not a failure: leaving a loop or meeting
//! an inner one in a root trace (LuaJIT's `LLEAVE`, `LINNER`) and hitting the loop-unroll
//! limit (`LUNROLL`) make it start the trace elsewhere or as a side trace. Any other abort,
//! such as an NYI bytecode or fast function, a blacklist or an error while recording,
//! leaves the code interpreted.

use std::path::Path;

use deadhead_core::{
    CompiledLanguage, Config, CorpusCx, FileDigest, GrammarSource, ScanRules, builtin_rules,
    digest_file, path_extension,
};
use deadhead_grammars::Registry;
use deadhead_lua::{LuaHost, Script, call, call_corpus};

const TRACED: &str = r#"
local M = { layout = 3 }

local function walk(t)
  local acc = 0
  for n in t:descendants(t:root()) do
    local s, e = t:range(n)
    acc = acc + t:kind_id(n) + (t:named(n) and 1 or 0) + e - s
    if t:is(n, "call") then acc = acc + 1 end
    for c in t:named_children(n) do acc = acc + c end
    local p = t:parent(n)
    if p ~= nil then acc = acc + p end
    if t:first_child(n) == nil then acc = acc + #t:text(n) + #t:kind(n) end
  end
  for n in t:nodes("call") do acc = acc + t:subtree_end(n) end
  for i = 0, t:unit_count() - 1 do
    for n in t:unit_nodes(i) do acc = acc + (t:binding(n) or 0) end
  end
  for i = 0, t:definition_count() - 1 do
    local d, _, id = t:definition(i)
    local from = t:range(d)
    acc = acc + id + t:name_len(id) + t:name_byte(id, 0) + #t:name(id) + (t:node_name(d) or 0)
    local s = t:innermost_scope(from, from)
    if s ~= nil then acc = acc + (t:scope_definition(s, id) or 0) + (t:scope_definition(s, id, from) or 0) end
  end
  for i = 0, t:reference_count() - 1 do
    local n, from, to, id = t:reference(i)
    acc = acc + id + to - from + (t:node_name(n) or 0)
  end
  acc = acc + (t:name_id("self") or 0) + t:name_count()
  return acc
end

-- Runs the walk until it is hot and reports each trace abort the trace selector does not
-- recover from, with where it happened and LuaJIT's error number (lj_traceerr.h), one per
-- line.
local SELECTOR = { [8] = true, [9] = true, [10] = true }
function M.aborts(t)
  local aborts, stops = {}, 0
  local util = require("jit.util")
  jit.flush()
  jit.attach(function(what, _, func, pc, code, extra)
    if what == "abort" and not SELECTOR[code] then
      local info = util.funcinfo(func, pc)
      aborts[#aborts + 1] = string.format("%s: error %s (%s)",
        tostring(info.loc), tostring(code), tostring(extra))
    elseif what == "stop" then
      stops = stops + 1
    end
  end, "trace")
  for _ = 1, 200 do walk(t) end
  jit.attach(function() end)
  return stops, table.concat(aborts, "\n")
end

return M
"#;

fn fixture() -> FileDigest {
    let registry = Registry::new();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../deadhead-grammars/tests/fixtures/corpus/python/complexity.py");
    let profile = registry.for_path(&path).unwrap();
    let compiled = CompiledLanguage::new(profile.clone()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    digest_file(&compiled, ScanRules::default(), &path, &bytes).unwrap()
}

#[test]
fn a_tree_walk_compiles_without_trace_aborts() {
    let digest = fixture();
    let view = digest.view();
    let (stops, aborts): (u32, String) =
        call(&Script::new("traced.lua", TRACED), "aborts", &view, ()).unwrap();
    assert!(stops > 0, "no trace compiled");
    assert!(aborts.is_empty(), "trace aborts:\n{aborts}");
}

const CORPUS_TRACED: &str = r#"
local M = { layout = 3 }

local function walk(c)
  local acc = 0
  for k = 0, c:edge_count() - 1 do
    local a, b, w = c:edge(k)
    acc = acc + (a + (b + w)) + c:community(a) + c:node_unit(b)
  end
  for k = 0, c:within_count() - 1 do
    local a, b, w = c:within_edge(k)
    acc = acc + (a + (b + w))
  end
  for k = 0, c:file_edge_count() - 1 do
    local a, b, w = c:file_edge(k)
    acc = acc + (a + (b + w))
  end
  for u = 0, c:unit_count() - 1 do
    acc = acc + c:unit_line(u) + c:unit_file(u) + c:value("function_length", u)
  end
  for k = 0, c:ref_count() - 1 do
    local f, n = c:ref(k)
    acc = acc + f + n
    for j = 0, c:candidate_count(k) - 1 do acc = acc + c:candidate(k, j) end
  end
  for k = 0, c:def_count() - 1 do
    local f, n, l = c:def(k)
    acc = acc + f + n + l
  end
  return acc
end

local SELECTOR = { [8] = true, [9] = true, [10] = true }
function M.aborts(c)
  local aborts, stops = {}, 0
  local util = require("jit.util")
  jit.flush()
  jit.attach(function(what, _, func, pc, code, extra)
    if what == "abort" and not SELECTOR[code] then
      local info = util.funcinfo(func, pc)
      aborts[#aborts + 1] = string.format("%s: error %s (%s)",
        tostring(info.loc), tostring(code), tostring(extra))
    elseif what == "stop" then
      stops = stops + 1
    end
  end, "trace")
  for _ = 1, 200 do walk(c) end
  jit.attach(function() end)
  return stops, table.concat(aborts, "\n")
end

return M
"#;

// The corpus readers compile too, once each part is loaded: the loads happen on the first
// walk, outside the hot loops.
#[test]
fn a_corpus_walk_compiles_without_trace_aborts() {
    let registry = Registry::new();
    let rust = CompiledLanguage::new(registry.language("rust").unwrap().clone()).unwrap();
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let paths = crate::support::core_sample();
    let files: Vec<FileDigest> = paths
        .iter()
        .map(|p| {
            digest_file(
                &rust,
                ScanRules::measuring(&rules),
                p,
                &std::fs::read(p).unwrap(),
            )
            .unwrap()
        })
        .collect();
    let config = Config::default();
    let cx = CorpusCx::new(&files, &config, &rules);
    let script = Script::new("corpus_traced.lua", CORPUS_TRACED);
    let (stops, aborts): (u32, String) = call_corpus(&script, "aborts", &cx).unwrap();
    assert!(stops > 0, "no trace compiled");
    assert!(aborts.is_empty(), "trace aborts:\n{aborts}");
}

// Wraps a bundled flag script in the abort counter above, measuring instead of walking.
const FLAG_HARNESS: &str = r#"
local M = { layout = 3 }
local SELECTOR = { [8] = true, [9] = true, [10] = true }
function M.aborts(t)
  local aborts, stops = {}, 0
  local util = require("jit.util")
  jit.flush()
  local function hook(what, _, func, pc, code, extra)
    if what == "abort" and not SELECTOR[code] then
      local info = util.funcinfo(func, pc)
      aborts[#aborts + 1] = string.format("%s: error %s (%s)",
        tostring(info.loc), tostring(code), tostring(extra))
    elseif what == "stop" then
      stops = stops + 1
    end
  end
  jit.attach(hook, "trace")
  for _ = 1, 200 do FLAG.measure(t) end
  jit.attach(hook)
  return stops, table.concat(aborts, "\n")
end
return M
"#;

/// Each bundled language's `flags` fixture, the one planting what every flag fires on,
/// digested with no rules.
fn fixtures() -> Vec<FileDigest> {
    let registry = Registry::new();
    let corpus =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-grammars/tests/fixtures/corpus");
    let mut digests = Vec::new();
    for profile in registry.profiles() {
        let Ok(entries) = std::fs::read_dir(corpus.join(&*profile.name)) else {
            continue;
        };
        let mut paths: Vec<_> = entries
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_stem().is_some_and(|stem| stem == "flags")
                    && path_extension(p).is_some_and(|ext| profile.extensions.contains(&ext.into()))
            })
            .collect();
        paths.sort();
        let compiled = CompiledLanguage::new(profile.clone()).unwrap();
        for path in paths {
            let bytes = std::fs::read(&path).unwrap();
            digests.push(digest_file(&compiled, ScanRules::default(), &path, &bytes).unwrap());
        }
    }
    digests
}

// The bundled flags run on every file of a scan, so an abort in one leaves the whole
// per-file stage interpreted.
#[test]
fn bundled_flags_compile_without_trace_aborts() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("lua/flags");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    assert_ne!(paths, [] as [std::path::PathBuf; 0]);
    let digests = fixtures();
    let mut failures = Vec::new();
    for path in &paths {
        let source = std::fs::read_to_string(path).unwrap();
        let wrapped = format!("local FLAG = (function()\n{source}\nend)()\n{FLAG_HARNESS}");
        let script = Script::new(path.file_name().unwrap().to_str().unwrap(), wrapped);
        for digest in &digests {
            let (_, aborts): (u32, String) = call(&script, "aborts", &digest.view(), ()).unwrap();
            if !aborts.is_empty() {
                failures.push(format!(
                    "{} on {}:\n{aborts}",
                    path.display(),
                    digest.path().display()
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "trace aborts:\n{}",
        failures.join("\n")
    );
}
