//! A pattern rule calling a Lua predicate against the same rule calling the built-in it
//! mirrors, digesting every Rust file under `DEADHEAD_BENCH_CORPUS`, or by default
//! `deadhead-core`'s own source, on one thread.
//!
//! `none` digests with no pattern rule, so each other reading minus it is the rule's cost.
//! `dense` tests every identifier for an enclosing call, one predicate call per identifier,
//! which is the per-match overhead at its worst; `sparse` tests each closure for a call
//! inside it, the shape of an ordinary lint rule.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use deadhead_core::{
    Band, CompiledLanguage, FileDigest, GrammarSource, PatternCx, PatternKind, PatternSpec,
    PredicateRegistry, RuleKind, ScanRules, ScriptSpec, ScriptStage, UnitScope,
    compile_pattern_query, digest_file,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaPredicate;
use deadhead_testkit::bench;

const ABOVE: &str = r"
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

const NO_DESCENDANT: &str = r"
local M = { layout = 3 }
function M.test(t, n, kind)
  for id = n + 1, t:subtree_end(n) - 1 do
    if t:kind(id) == kind then return false end
  end
  return true
end
return M
";

/// Each rule as the built-in predicate writes it and as the Lua one does.
const RULES: [(&str, &str, &str); 2] = [
    (
        "dense",
        r#"((identifier) @hit (#has-ancestor? @hit "call_expression"))"#,
        r#"((identifier) @hit (#above? @hit "call_expression"))"#,
    ),
    (
        "sparse",
        r#"((closure_expression) @hit (#not-has-descendant? @hit "call_expression"))"#,
        r#"((closure_expression) @hit (#no_descendant? @hit "call_expression"))"#,
    ),
];

fn rust_files(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out: Vec<_> = bench::files_under(root)
        .into_iter()
        .filter(|path| path.extension().is_some_and(|e| e == "rs"))
        .map(|path| {
            let bytes = std::fs::read(&path).expect("corpus file is readable");
            (path, bytes)
        })
        .collect();
    out.sort();
    out
}

fn predicate(name: &str, source: &str) -> LuaPredicate {
    let spec = ScriptSpec {
        name: name.to_owned(),
        kind: RuleKind::Flag {
            severity: Band::Warn,
        },
        scope: UnitScope::Any,
        stage: ScriptStage::Predicate,
        path: PathBuf::from(format!("{name}.lua")),
        hash: blake3::hash(source.as_bytes()),
        source: source.into(),
        origin: PathBuf::from(".deadhead.toml"),
        description: None,
    };
    LuaPredicate::load(&spec).expect("bench predicate loads")
}

fn digest_all(language: &CompiledLanguage, files: &[(PathBuf, Vec<u8>)]) -> Vec<FileDigest> {
    files
        .iter()
        .map(|(path, bytes)| {
            digest_file(language, ScanRules::default(), path, bytes).expect("digests")
        })
        .collect()
}

fn hits(digests: &[FileDigest]) -> usize {
    digests
        .iter()
        .map(|d| d.index().patterns().hits("hit").len())
        .sum()
}

/// The built-in predicates and the two Lua ones the rules call.
fn with_lua_predicates() -> PredicateRegistry {
    let mut registry = (*PredicateRegistry::builtin()).clone();
    registry.insert("above?".to_owned(), Arc::new(predicate("above", ABOVE)));
    registry.insert(
        "no_descendant?".to_owned(),
        Arc::new(predicate("no_descendant", NO_DESCENDANT)),
    );
    registry
}

/// The flag every rule's `@hit` capture raises.
fn hit_spec() -> PatternSpec {
    PatternSpec {
        name: "hit".to_owned(),
        message: "m".to_owned(),
        severity: Band::Warn,
        kind: PatternKind::Flag,
        guard: false,
        scope: UnitScope::Any,
    }
}

fn predicates(c: &mut Criterion) {
    let root = bench::rust_corpus();
    let files = rust_files(&root);
    let rust = Registry::new()
        .language("rust")
        .expect("rust is bundled")
        .clone();
    let registry = with_lua_predicates();
    let spec = hit_spec();
    let with = |query: &str| {
        let compiled = compile_pattern_query(
            &rust.language,
            query,
            Path::new("rust.patterns.scm"),
            PatternCx {
                specs: std::slice::from_ref(&spec),
                registry: &registry,
            },
        )
        .expect("bench query compiles");
        CompiledLanguage::new(rust.clone())
            .expect("queries compile")
            .with_patterns(vec![compiled])
    };
    let plain = CompiledLanguage::new(rust.clone()).expect("queries compile");
    let mut group = c.benchmark_group("predicate");
    group.sample_size(10);
    group.bench_function("none", |b| b.iter(|| digest_all(&plain, black_box(&files))));
    for (name, builtin, lua) in RULES {
        let (builtin, lua) = (with(builtin), with(lua));
        let expected = hits(&digest_all(&builtin, &files));
        assert_eq!(hits(&digest_all(&lua, &files)), expected, "{name}");
        eprintln!(
            "predicate bench: {} ({} files), {name}: {expected} hits",
            root.display(),
            files.len()
        );
        group.bench_function(format!("{name}_builtin"), |b| {
            b.iter(|| digest_all(&builtin, black_box(&files)));
        });
        group.bench_function(format!("{name}_lua"), |b| {
            b.iter(|| digest_all(&lua, black_box(&files)));
        });
    }
    group.finish();
}

criterion_group!(benches, predicates);
criterion_main!(benches);
