//! A full walk of one large file through `deadhead.tree` against the same walk in Rust.
//! The file is `DEADHEAD_BENCH_FILE`, or by default the largest grammar test fixture.
//!
//! Three walks each: `range` visits ids in order through the `descendants` iterator, `ids`
//! the same order with a numeric `for`, and `links` follows first-child and next-sibling
//! links, as a walk that prunes does. Each reads a node's kind, named flag and byte span,
//! and sums them per node before adding to the total: Lua numbers are doubles, and a chain
//! of dependent float adds into one accumulator would time add latency, not the walk.

use std::hint::black_box;
use std::path::{Path, PathBuf};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use deadhead_core::{CompiledLanguage, FileDigest, FlatTree, GrammarSource, NodeId, digest_file};
use deadhead_grammars::Registry;
use deadhead_lua::{Script, call};

const WALK: &str = r"
local M = { layout = 3 }

function M.range(t)
  local acc = 0
  for n in t:descendants(t:root()) do
    local s, e = t:range(n)
    acc = acc + (t:kind_id(n) + (t:named(n) and 1 or 0) + (e - s))
  end
  return acc
end

function M.ids(t)
  local acc = 0
  for n = 0, t:subtree_end(t:root()) - 1 do
    local s, e = t:range(n)
    acc = acc + (t:kind_id(n) + (t:named(n) and 1 or 0) + (e - s))
  end
  return acc
end

function M.links(t)
  local acc, stack, top = 0, { t:root() }, 1
  while top > 0 do
    local n = stack[top]
    top = top - 1
    local s, e = t:range(n)
    acc = acc + (t:kind_id(n) + (t:named(n) and 1 or 0) + (e - s))
    local c = t:first_child(n)
    local base = top
    while c ~= nil do
      top = top + 1
      stack[top] = c
      c = t:next_sibling(c)
    end
    -- children were pushed first to last; reverse them so the first pops first
    local i, j = base + 1, top
    while i < j do
      stack[i], stack[j] = stack[j], stack[i]
      i, j = i + 1, j - 1
    end
  end
  return acc
end

return M
";

fn visit(flat: &FlatTree, n: NodeId) -> usize {
    let range = flat.byte_range(n);
    usize::from(flat.kind(n)) + usize::from(flat.is_named(n)) + range.end - range.start
}

fn rust_range(flat: &FlatTree) -> usize {
    flat.descendants(flat.root()).map(|n| visit(flat, n)).sum()
}

fn rust_links(flat: &FlatTree) -> usize {
    let mut acc = 0;
    let mut stack = vec![flat.root()];
    while let Some(n) = stack.pop() {
        acc += visit(flat, n);
        let base = stack.len();
        stack.extend(flat.children(n));
        stack[base..].reverse();
    }
    acc
}

fn bench_file(registry: &Registry) -> PathBuf {
    if let Some(path) = std::env::var_os("DEADHEAD_BENCH_FILE") {
        return PathBuf::from(path);
    }
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-grammars/tests/fixtures/corpus");
    let mut dirs = vec![root];
    let mut best = (0, PathBuf::new());
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("fixture directory is readable") {
            let path = entry.expect("directory entry is readable").path();
            if path.is_dir() {
                dirs.push(path);
            } else if registry.for_path(&path).is_some() {
                let len = path.metadata().expect("fixture is readable").len();
                if len > best.0 {
                    best = (len, path);
                }
            }
        }
    }
    best.1
}

fn digest(registry: &Registry, path: &Path) -> FileDigest {
    let profile = registry
        .for_path(path)
        .expect("a bundled grammar claims the file");
    let compiled = CompiledLanguage::new(profile.clone()).expect("bundled queries compile");
    let bytes = std::fs::read(path).expect("bench file is readable");
    digest_file(&compiled, &[], &[], path, &bytes, 0).expect("bench file digests")
}

fn walk(c: &mut Criterion) {
    let registry = Registry::new();
    let path = bench_file(&registry);
    let digest = digest(&registry, &path);
    let view = digest.view();
    let flat = view.flat;
    let script = Script::new("walk_bench.lua", WALK);
    let expected = rust_range(flat);
    assert_eq!(rust_links(flat), expected);
    for function in ["range", "ids", "links"] {
        let got: usize = call(&script, function, &view, ()).expect("bench walk runs");
        assert_eq!(got, expected, "{function}");
    }
    eprintln!(
        "walk bench: {} ({} nodes)",
        path.display(),
        flat.node_count()
    );

    let mut group = c.benchmark_group("walk");
    group.throughput(Throughput::Elements(flat.node_count() as u64));
    group.bench_function("rust_range", |b| b.iter(|| rust_range(black_box(flat))));
    group.bench_function("rust_links", |b| b.iter(|| rust_links(black_box(flat))));
    for function in ["range", "ids", "links"] {
        group.bench_function(format!("lua_{function}"), |b| {
            b.iter(|| call::<usize>(&script, function, black_box(&view), ()).expect("walk runs"));
        });
    }
    group.finish();
}

criterion_group!(benches, walk);
criterion_main!(benches);
