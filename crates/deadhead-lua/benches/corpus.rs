//! A walk over every edge of a corpus's unit graph through `deadhead.corpus` against the same
//! walk in Rust. The corpus is every file a bundled grammar claims under
//! `DEADHEAD_BENCH_CORPUS`, or by default `deadhead-core`'s own source.
//!
//! `lua_load` opens the corpus and loads the unit graph's columns without walking them, so
//! `lua_edges` minus `lua_load` is one walk, and `lua_edges100` runs it a hundred times in
//! one call for a reading above the load's noise. A walk visits the cross-file and the
//! within-file edges and sums a node pair and weight per edge, adding them before the total
//! for the reason `walk.rs` gives.

use std::hint::black_box;
use std::path::{Path, PathBuf};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use deadhead_core::{
    CompiledLanguage, Config, CorpusCx, FileDigest, GrammarSource, builtin_rules, digest_file,
};
use deadhead_grammars::Registry;
use deadhead_lua::{LuaHost, Script, call_corpus};
use rayon::prelude::*;

const WALK: &str = r"
local M = { layout = 3 }

function M.load(c)
  return c:edge_count()
end

local function walk(c)
  local acc = 0
  for k = 0, c:edge_count() - 1 do
    local a, b, w = c:edge(k)
    acc = acc + (a + (b + w))
  end
  for k = 0, c:within_count() - 1 do
    local a, b, w = c:within_edge(k)
    acc = acc + (a + (b + w))
  end
  return acc
end

M.edges = walk

function M.edges100(c)
  local acc = 0
  for _ = 1, 100 do acc = walk(c) end
  return acc
end

return M
";

#[allow(clippy::cast_precision_loss, reason = "node ids are far below 2^52")]
fn rust_edges(cx: &CorpusCx<'_>) -> f64 {
    let graph = cx.unit_graph();
    graph
        .edges
        .iter()
        .chain(&graph.within_edges)
        .map(|(&(a, b), &w)| a as f64 + (b as f64 + w))
        .sum()
}

fn corpus_root() -> PathBuf {
    std::env::var_os("DEADHEAD_BENCH_CORPUS").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-core/src"),
        PathBuf::from,
    )
}

fn files_under(root: &Path, registry: &Registry) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("corpus directory is readable") {
            let path = entry.expect("directory entry is readable").path();
            if path.is_dir() {
                dirs.push(path);
            } else if registry.for_path(&path).is_some() {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn digests(registry: &Registry, paths: &[PathBuf]) -> Vec<FileDigest> {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let mut languages: Vec<(String, CompiledLanguage)> = Vec::new();
    for path in paths {
        let profile = registry.for_path(path).expect("collected by grammar");
        if !languages.iter().any(|(n, _)| n.as_str() == profile.name) {
            let compiled = CompiledLanguage::new(profile.clone()).expect("queries compile");
            languages.push((profile.name.to_string(), compiled));
        }
    }
    paths
        .par_iter()
        .map(|path| {
            let name = &registry.for_path(path).expect("collected by grammar").name;
            let (_, language) = languages
                .iter()
                .find(|(n, _)| n.as_str() == name)
                .expect("compiled above");
            let bytes = std::fs::read(path).expect("corpus file is readable");
            digest_file(language, &rules, &[], path, &bytes, 0).expect("corpus file digests")
        })
        .collect()
}

fn edges(c: &mut Criterion) {
    let registry = Registry::new();
    let root = corpus_root();
    let files = digests(&registry, &files_under(&root, &registry));
    let config = Config::default();
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let cx = CorpusCx::new(&files, &config, &rules);
    let edge_count = cx.unit_graph().edges.len() + cx.unit_graph().within_edges.len();
    let script = Script::new("corpus_bench.lua", WALK);
    let got: f64 = call_corpus(&script, "edges", &cx).expect("bench walk runs");
    assert!((got - rust_edges(&cx)).abs() < 1e-6 * got.abs().max(1.0));
    eprintln!(
        "corpus bench: {} ({} files, {} nodes, {} cross-file and {} within-file edges)",
        root.display(),
        files.len(),
        cx.unit_graph().units.len(),
        cx.unit_graph().edges.len(),
        cx.unit_graph().within_edges.len(),
    );

    let mut group = c.benchmark_group("corpus");
    group.throughput(Throughput::Elements(edge_count as u64));
    group.bench_function("rust_edges", |b| b.iter(|| rust_edges(black_box(&cx))));
    for function in ["load", "edges", "edges100"] {
        group.bench_function(format!("lua_{function}"), |b| {
            b.iter(|| call_corpus::<f64>(&script, function, black_box(&cx)).expect("walk runs"));
        });
    }
    group.finish();
}

criterion_group!(benches, edges);
criterion_main!(benches);
