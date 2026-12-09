//! Parse, flatten, and a full pre-order walk over native nodes against one over the flat
//! tree, across every file under `DEADHEAD_BENCH_DIR` (default: the test corpus) that a
//! bundled grammar claims.

use std::hint::black_box;
use std::path::{Path, PathBuf};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use deadhead_core::{FlatTree, GrammarSource, LanguageProfile};
use deadhead_grammars::Registry;
use tree_sitter::{Parser, Tree};

struct Source<'r> {
    profile: &'r LanguageProfile,
    text: String,
}

fn bench_dir() -> PathBuf {
    std::env::var_os("DEADHEAD_BENCH_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/corpus"),
        PathBuf::from,
    )
}

fn sources<'r>(registry: &'r Registry, root: &Path) -> Vec<Source<'r>> {
    let mut files = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("bench directory is readable") {
            let path = entry.expect("directory entry is readable").path();
            if path.is_dir() {
                dirs.push(path);
            } else if let Some(profile) = registry.for_path(&path) {
                files.push((path, profile));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
        .into_iter()
        .filter_map(|(path, profile)| {
            let text = std::fs::read_to_string(path).ok()?;
            Some(Source { profile, text })
        })
        .collect()
}

fn parse_all(sources: &[Source<'_>]) -> Vec<Tree> {
    let mut parser = Parser::new();
    sources
        .iter()
        .map(|s| {
            parser
                .set_language(&s.profile.language)
                .expect("bundled grammar loads");
            parser.parse(&s.text, None).expect("parse without timeout")
        })
        .collect()
}

/// The per-node reads a metric makes: kind, named flag and byte span.
fn native_walk(tree: &Tree) -> usize {
    let mut acc = 0;
    let mut cursor = tree.walk();
    'walk: loop {
        let node = cursor.node();
        acc += usize::from(node.kind_id()) + usize::from(node.is_named()) + node.end_byte()
            - node.start_byte();
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    acc
}

fn flat_walk(flat: &FlatTree) -> usize {
    flat.descendants(flat.root())
        .map(|n| {
            let bytes = flat.byte_range(n);
            usize::from(flat.kind(n)) + usize::from(flat.is_named(n)) + bytes.end - bytes.start
        })
        .sum()
}

fn flatten(c: &mut Criterion) {
    let registry = Registry::new();
    let dir = bench_dir();
    let sources = sources(&registry, &dir);
    let trees = parse_all(&sources);
    let flats: Vec<FlatTree> = trees.iter().map(FlatTree::from_tree).collect();
    let nodes: usize = flats.iter().map(FlatTree::node_count).sum();
    let memory: usize = flats.iter().map(FlatTree::memory_bytes).sum();
    eprintln!(
        "{}: {} files, {nodes} nodes, flat trees {} MiB",
        dir.display(),
        sources.len(),
        memory >> 20
    );

    let mut group = c.benchmark_group("flatten");
    group.sample_size(10);
    group.throughput(Throughput::Elements(nodes as u64));
    group.bench_function("parse", |b| b.iter(|| parse_all(black_box(&sources))));
    group.bench_function("flatten", |b| {
        b.iter(|| {
            trees
                .iter()
                .map(|t| FlatTree::from_tree(black_box(t)))
                .collect::<Vec<_>>()
        });
    });
    group.bench_function("walk_native", |b| {
        b.iter(|| {
            trees
                .iter()
                .map(|t| native_walk(black_box(t)))
                .sum::<usize>()
        });
    });
    group.bench_function("walk_flat", |b| {
        b.iter(|| flats.iter().map(|f| flat_walk(black_box(f))).sum::<usize>());
    });
    group.finish();
}

criterion_group!(benches, flatten);
criterion_main!(benches);
