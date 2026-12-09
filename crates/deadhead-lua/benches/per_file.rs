//! The per-file stage, digesting every file of a corpus with every built-in rule on, on one
//! thread and on the default rayon pool. A corpus takes seconds per pass, so this times whole
//! passes and keeps the fastest rather than sampling with criterion.
//!
//! `DEADHEAD_BENCH_CORPUS` names the root (default `deadhead-core`'s own source) and
//! `DEADHEAD_BENCH_REPS` the passes per reading (default 3). Every file a bundled grammar reads
//! is digested. `rules` re-measures the digested files alone, the share of the stage the
//! rules take. The per-rule hit totals are printed so two builds can be checked to report
//! the same findings.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deadhead_core::{
    BUILTIN_RULES, CompiledLanguage, FileDigest, GrammarSource, Measure, OPTIONAL_RULES, RuleSet,
    digest_file, measure_file,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use rayon::prelude::*;

fn corpus_root() -> PathBuf {
    std::env::var_os("DEADHEAD_BENCH_CORPUS").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-core/src"),
        PathBuf::from,
    )
}

fn reps() -> usize {
    std::env::var("DEADHEAD_BENCH_REPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3)
}

/// A corpus file: the index of its compiled language, its path and its bytes.
type File = (usize, PathBuf, Vec<u8>);

/// Every file under `root` a bundled grammar reads.
fn corpus(root: &Path, registry: &Registry) -> (Vec<CompiledLanguage>, Vec<File>) {
    let mut languages: Vec<CompiledLanguage> = Vec::new();
    let mut files = Vec::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("corpus directory is readable") {
            let path = entry.expect("directory entry is readable").path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let Some(profile) = registry.for_path(&path) else {
                continue;
            };
            let at = languages
                .iter()
                .position(|l| l.profile().extensions == profile.extensions)
                .unwrap_or_else(|| {
                    languages
                        .push(CompiledLanguage::new(profile.clone()).expect("queries compile"));
                    languages.len() - 1
                });
            let bytes = std::fs::read(&path).expect("corpus file is readable");
            files.push((at, path, bytes));
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    (languages, files)
}

/// Every built-in and optional rule, the bundled flags loaded as a scan loads them.
fn rules() -> RuleSet {
    let host = LuaHost::default();
    BUILTIN_RULES
        .iter()
        .chain(&OPTIONAL_RULES)
        .map(|r| r.resolve(Some(&host)).expect("bundled flags load"))
        .collect()
}

fn digest_one(
    languages: &[CompiledLanguage],
    rules: &RuleSet,
    (at, path, bytes): &File,
) -> Option<FileDigest> {
    digest_file(&languages[*at], rules, &[], path, bytes, 0).ok()
}

fn fastest(reps: usize, mut pass: impl FnMut()) -> Duration {
    (0..reps)
        .map(|_| {
            let start = Instant::now();
            pass();
            start.elapsed()
        })
        .min()
        .expect("at least one pass")
}

fn main() {
    // `cargo bench` passes `--bench`; anything else, such as a filter, is ignored.
    let root = corpus_root();
    let registry = Registry::new();
    let (languages, files) = corpus(&root, &registry);
    let rules = rules();
    let reps = reps();
    let digests: Vec<FileDigest> = files
        .par_iter()
        .filter_map(|f| digest_one(&languages, &rules, f))
        .collect();
    eprintln!(
        "per_file bench: {} ({} files, {} digested, {} rules, {} threads, best of {reps})",
        root.display(),
        files.len(),
        digests.len(),
        rules.len(),
        rayon::current_num_threads()
    );
    for (k, rule) in rules.iter().enumerate() {
        let total: usize = digests
            .iter()
            .map(|d| match &d.measures()[k] {
                Measure::Hits(hits) => hits.len(),
                Measure::Units(values) => values.iter().sum(),
            })
            .sum();
        eprintln!("  {:<24} {total}", rule.name());
    }
    let single = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .expect("a one-thread pool builds");
    let one = single.install(|| {
        fastest(reps, || {
            for f in &files {
                std::hint::black_box(digest_one(&languages, &rules, f));
            }
        })
    });
    let many = fastest(reps, || {
        files.par_iter().for_each(|f| {
            std::hint::black_box(digest_one(&languages, &rules, f));
        });
    });
    let measure = single.install(|| {
        fastest(reps, || {
            for d in &digests {
                std::hint::black_box(measure_file(&d.view(), &rules).expect("measures"));
            }
        })
    });
    eprintln!(
        "  stage, 1 thread   {:>9.3} s\n  stage, {} threads {:>9.3} s\n  rules, 1 thread   {:>9.3} s",
        one.as_secs_f64(),
        rayon::current_num_threads(),
        many.as_secs_f64(),
        measure.as_secs_f64()
    );
}
