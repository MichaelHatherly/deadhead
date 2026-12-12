//! Naturalness: trigram models trained on the scanned corpus, cross-entropy per function
//! read against the corpus model interpolated with the function's own file. Ports
//! Dendro.jl's `test/naturalness.jl`.

use deadhead_lua::LuaHost;
use std::fmt::Write as _;
use std::fs;

use crate::support::digests;

use deadhead_core::{
    AnalyzeRequest, Band, CACHE_LAMBDA, Config, ConfigChoice, CorpusCache, CorpusCx, FileDigest,
    Finding, FindingKind, MIN_UNIT_TOKENS, NGramModel, TokenTable, UnnaturalReading, analyze,
    cluster_unnatural, interpolated_cross_entropy, token_stream,
};
use deadhead_grammars::Registry;
use digests::digest;
use tempfile::TempDir;

fn model(streams: &[Vec<u32>]) -> NGramModel {
    NGramModel::new(streams.iter().map(Vec::as_slice))
}

/// Twelve one-line functions of one idiom, the corpus the ranking items read against.
fn common() -> String {
    (1..=12)
        .map(|i| format!("g{i}(x) = x + {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

const ODD: &str = "function odd(xs)\n    while true\n        try\n            break\n        catch\n        end\n    end\nend\n";

/// `:unnatural` over `files` under `reading`, starting from the models `cache` holds.
fn unnatural_from(
    files: &[FileDigest],
    reading: &UnnaturalReading,
    cache: Option<&CorpusCache>,
) -> Vec<Finding> {
    let config = Config::default();
    cluster_unnatural(
        &CorpusCx::new(files, &config, &[]).with_cache(cache),
        reading,
    )
}

/// `:unnatural` over `files` under `reading`, every model trained afresh.
fn unnatural(files: &[FileDigest], reading: &UnnaturalReading) -> Vec<Finding> {
    unnatural_from(files, reading, None)
}

/// Every scored unit reported, under no corpus or unit token floor.
fn reading_all(cut: f64) -> UnnaturalReading {
    UnnaturalReading {
        min_tokens: 0,
        min_unit_tokens: 0,
        ..UnnaturalReading::new((400, 500), cut)
    }
}

// Identifiers reduce to their node type; anonymous tokens (keywords, and in Julia the
// `operator` node) keep their grammar token. The name is gone.
#[test]
fn token_stream_abstracts_names_and_keeps_grammar_tokens() {
    let files = digest(&[("julia", "f.jl", "function f(x)\n    return x + 1\nend\n")]);
    let view = files[0].view();
    let toks = token_stream(&view, &view.units()[0]);
    assert!(toks.contains(&"identifier"));
    assert!(toks.contains(&"operator"));
    assert!(toks.contains(&"return"));
    assert!(!toks.contains(&"x"));
}

// A nested callable is its own unit, so its tokens stay out of the enclosing stream.
#[test]
fn token_stream_stops_at_a_nested_callable() {
    let src =
        "function outer(x)\n    inner(y) = while y\n        break\n    end\n    return x\nend\n";
    let files = digest(&[("julia", "f.jl", src)]);
    let view = files[0].view();
    let outer = view
        .units()
        .iter()
        .find(|u| view.unit_name(u) == "outer")
        .unwrap();
    let toks = token_stream(&view, outer);
    assert!(toks.contains(&"return"));
    assert!(!toks.contains(&"while"));
    assert!(!toks.contains(&"break"));
}

// Add-one smoothing over the trained vocabulary, the start sentinel left out of it: after
// training on `a b`, `a` following two starts was seen once in one context, out of a
// vocabulary of two.
#[test]
fn the_model_smooths_add_one_over_its_vocabulary() {
    let mut table = TokenTable::new();
    let streams = vec![table.intern_all(&["a", "b"])];
    let m = model(&streams);
    assert_eq!(m.vocabulary(), 2);
    // p(a | ^ ^) = (1 + 1) / (1 + 2), p(b | ^ a) = (1 + 1) / (1 + 2).
    let expected = -(2.0f64 / 3.0).log2();
    let ce = interpolated_cross_entropy(&streams[0], &m, &m, 1.0);
    assert!((ce - expected).abs() < 1e-12, "{ce} vs {expected}");
    assert!(interpolated_cross_entropy(&[], &m, &m, 1.0).abs() < f64::EPSILON);
}

#[test]
fn entropy_ranks_the_surprising_function_higher() {
    let mut table = TokenTable::new();
    let common = ["identifier", "=", "identifier", "+", "integer_literal"];
    let novel = ["while", "identifier", "<", "identifier", "break"];
    let streams = vec![table.intern_all(&common); 50];
    let m = model(&streams);
    let novel = table.intern_all(&novel);
    let ce = |toks: &[u32]| interpolated_cross_entropy(toks, &m, &m, 1.0);
    assert!(ce(&streams[0]) < ce(&novel));
}

#[test]
fn the_cache_lowers_entropy_for_a_file_local_idiom() {
    let mut table = TokenTable::new();
    let idiom_a = ["identifier", "=", "identifier", "+", "integer_literal"];
    let idiom_b = ["while", "identifier", "<", "identifier", "break"];
    // The corpus is almost all idiom A, so idiom B is globally surprising.
    let global = model(&vec![table.intern_all(&idiom_a); 50]);
    // A file that consistently uses idiom B: the cache learns it as local idiom.
    let local = vec![table.intern_all(&idiom_b); 10];
    let cache = model(&local);
    let global_only = interpolated_cross_entropy(&local[0], &global, &global, 1.0);
    let with_cache = interpolated_cross_entropy(&local[0], &global, &cache, CACHE_LAMBDA);
    assert!(with_cache < global_only);
}

#[test]
fn cluster_unnatural_guards_a_thin_corpus() {
    let files = digest(&[("julia", "f.jl", "function f()\n    1\nend\n")]);
    let reading = UnnaturalReading::new((400, 500), 0.95);
    assert_eq!(
        unnatural(&files, &reading),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn cluster_unnatural_ranks_the_odd_function_out_first() {
    let src = format!("{}\n{ODD}\n", common());
    let files = digest(&[("julia", "c.jl", &src)]);
    let found = unnatural(&files, &reading_all(0.9));
    assert_ne!(found, [] as [deadhead_core::Finding; 0]);
    assert_eq!(found[0].metric, "unnatural");
    assert_eq!(found[0].kind, FindingKind::Scalar);
    assert_eq!(found[0].locations[0].unit, "odd");
}

// Two scores travel with the finding, and the directive marks it.
#[test]
fn unnatural_carries_both_scores_and_honours_a_directive() {
    let src = format!("{}\n# deadhead-ignore: unnatural\n{ODD}\n", common());
    let files = digest(&[("julia", "c.jl", &src)]);
    let found = unnatural(&files, &reading_all(0.9));
    let odd: Vec<_> = found
        .iter()
        .filter(|f| f.locations[0].unit == "odd")
        .collect();
    assert_eq!(odd.len(), 1);
    assert!(odd[0].value.unwrap() > 0);
    assert!(odd[0].percentile.is_some());
    assert!(odd[0].suppressed);
}

// A mean over a handful of tokens is sampling noise, so a short function sits under the
// unit floor: it trains the model but is neither reported nor sampled into a percentile.
#[test]
fn cluster_unnatural_leaves_a_function_under_the_token_floor_unscored() {
    let reading = UnnaturalReading {
        min_tokens: 0,
        ..UnnaturalReading::new((400, 500), 0.9)
    };
    let looped =
        "    while xs\n        try\n            break\n        catch\n        end\n    end\n";
    let short = format!("{}\nfunction odd(xs)\n{looped}end\n", common());
    let files = digest(&[("julia", "c.jl", &short)]);
    assert_eq!(
        unnatural(&files, &reading),
        [] as [deadhead_core::Finding; 0]
    );

    // The same structure at length is scored, and ranks alone.
    let long = format!("{}\nfunction odd(xs)\n{}end\n", common(), looped.repeat(4));
    let files = digest(&[("julia", "c.jl", &long)]);
    let found = unnatural(&files, &reading);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].locations[0].unit, "odd");
    assert_eq!(found[0].percentile, Some(1.0));

    let view = files[0].view();
    for u in view.units() {
        let n = token_stream(&view, u).len();
        if view.unit_name(u) == "odd" {
            assert!(n >= MIN_UNIT_TOKENS);
        } else {
            assert!(n < MIN_UNIT_TOKENS);
        }
    }
}

// Each language trains its own model: a Python file beside the Julia corpus neither
// joins the Julia ranking nor trains its model.
#[test]
fn a_model_never_mixes_languages() {
    let src = format!("{}\n{ODD}\n", common());
    let julia = digest(&[("julia", "c.jl", &src)]);
    let mixed = digest(&[
        ("julia", "c.jl", &src),
        ("python", "p.py", "def p(x):\n    while x:\n        break\n"),
    ]);
    let reading = reading_all(0.0);
    let only_julia = unnatural(&julia, &reading);
    let both = unnatural(&mixed, &reading);
    let julia_part: Vec<_> = both
        .iter()
        .filter(|f| f.locations[0].file == "c.jl")
        .cloned()
        .collect();
    assert_eq!(julia_part, only_julia);
    assert!(both.iter().any(|f| f.locations[0].file == "p.py"));
}

// A cache keeps each language's model and every file's tokens between scans. After an edit,
// an addition and a removal its findings equal a cold scan's, and only the files that changed
// are tokenised again; a token whose last use went still leaves the vocabulary.
#[test]
fn the_naturalness_cache_tokenises_only_changed_files_and_changes_no_result() {
    let reading = reading_all(0.5);
    let cache = CorpusCache::new();
    let odd = format!("{}\n{ODD}\n", common());
    let rare = "function rare(xs)\n    for x in xs\n        x || continue\n    end\nend\n";
    let mut spec = vec![
        ("julia", "a.jl", common()),
        ("julia", "b.jl", odd.clone()),
        ("julia", "c.jl", rare.to_owned()),
        (
            "python",
            "p.py",
            "def p(x):\n    while x:\n        break\n".to_owned(),
        ),
    ];
    let check = |spec: &[(&str, &str, String)]| {
        let spec: Vec<_> = spec.iter().map(|(l, p, s)| (*l, *p, s.as_str())).collect();
        let files = digest(&spec);
        assert_eq!(
            unnatural_from(&files, &reading, Some(&cache)),
            unnatural(&files, &reading),
        );
        cache.naturalness.tokenised()
    };
    assert_eq!(check(&spec), 4);
    assert_eq!(check(&spec), 4);

    spec[0].2 = format!("{}\nh(x) = x * 2\n", common());
    assert_eq!(check(&spec), 5);

    spec.push(("julia", "d.jl", odd.replace("odd", "even")));
    assert_eq!(check(&spec), 6);

    spec.remove(2);
    assert_eq!(check(&spec), 6);
    spec.remove(1);
    assert_eq!(check(&spec), 6);
}

// The pass runs in a default scan and scores against the configured band.
#[test]
fn analyze_reports_unnatural_under_the_configured_band() {
    let dir = TempDir::new().unwrap();
    let body = "    if xs > 0\n        ys = xs * 2\n        return ys + 1\n    end\n".repeat(4);
    let mut src = String::new();
    for i in 0..40 {
        let _ = write!(src, "function f{i}(xs)\n{body}    return xs\nend\n");
    }
    fs::write(dir.path().join("m.jl"), &src).unwrap();
    let config = Config::from_toml("[bands]\nunnatural = [1, 2]\n", dir.path())
        .unwrap()
        .config;
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.path().to_owned()])
        }
    };
    let found = analyze(&req, &Registry::new()).unwrap().findings;
    let unnatural: Vec<_> = found.iter().filter(|f| f.metric == "unnatural").collect();
    assert_eq!(unnatural.len(), 40);
    assert!(unnatural.iter().all(|f| f.absolute == Band::High));
}
