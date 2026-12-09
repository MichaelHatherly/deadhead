//! `:distant_definition` over inline files. Ports Dendro.jl's `test/distant_definition.jl`.

use crate::support::digests;

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use deadhead_core::{
    AnalyzeRequest, Band, CompiledLanguage, Config, ConfigChoice, ConfigSources, FileDigest,
    Finding, FindingKind, GrammarSource, LanguageProfile, MIN_DISTANT_DEFINITION_DEFS, Reading,
    analyze, cluster_distant_definition, corpus_symbols, digest_file,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use digests::digest;
use tempfile::TempDir;

fn distant_in(files: &[FileDigest], band: (usize, usize)) -> Vec<Finding> {
    let reading = Reading {
        band,
        cut: 0.95,
        min_files: MIN_DISTANT_DEFINITION_DEFS,
    };
    cluster_distant_definition(files, &corpus_symbols(files), &reading).findings
}

fn distant(src: &str, band: (usize, usize)) -> Vec<Finding> {
    distant_in(&digest(&[("julia", "f.jl", src)]), band)
}

fn only(found: Vec<Finding>) -> Finding {
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

fn sites(f: &Finding) -> Vec<(&str, usize)> {
    f.locations
        .iter()
        .map(|l| (l.unit.as_str(), l.line))
        .collect()
}

const FAR: &str =
    "const MESSAGE = \"boom\"\n\na() = 1\nb() = 2\nc() = 3\nd() = 4\n\nuse() = MESSAGE\n";

// `MESSAGE` is read only by `use`, four definitions further down the file. The score is
// that count of definitions between the two, and the second location is the use.
#[test]
fn distant_definition_flags_a_definition_sitting_far_from_its_nearest_use() {
    let f = only(distant(FAR, (3, 5)));
    assert_eq!(f.metric, "distant_definition");
    assert_eq!(f.kind, FindingKind::Scalar);
    assert_eq!(f.value, Some(4));
    assert_eq!(f.absolute, Band::Warn);
    // One file, so the percentile stays off and the absolute band alone fires.
    assert_eq!(f.percentile, None);
    assert_eq!(sites(&f), [("MESSAGE", 1), ("use", 8)]);
    assert_eq!(f.locations[1].label, "nearest use of MESSAGE");
}

// `MESSAGE` is read by the definition directly below it, so nothing sits between them.
#[test]
fn distant_definition_leaves_a_definition_beside_its_use_alone() {
    let src = "const MESSAGE = \"boom\"\nuse() = MESSAGE\n\na() = 1\nb() = 2\nc() = 3\nd() = 4\n";
    assert_eq!(distant(src, (3, 5)), [] as [deadhead_core::Finding; 0]);
}

// `h` is read from the top of the file and from the bottom: a file-wide helper has a use
// close by wherever it sits, so the gap to the nearest use is zero.
#[test]
fn distant_definition_scores_the_nearest_use_not_the_mean_of_them() {
    let src = "top() = h()\nh() = 1\na() = 1\nb() = 2\nc() = 3\nbottom() = h()\n";
    assert_eq!(distant(src, (2, 3)), [] as [deadhead_core::Finding; 0]);
}

// Julia resolves a top-level name whatever the order, so a definition can sit below
// everything that uses it. The distance is what the rule reads, not the direction.
#[test]
fn distant_definition_reads_a_use_above_the_definition_too() {
    let src = "use() = MESSAGE\na() = 1\nb() = 2\nc() = 3\nconst MESSAGE = \"boom\"\n";
    let f = only(distant(src, (3, 5)));
    assert_eq!(f.value, Some(3));
    assert_eq!(sites(&f), [("MESSAGE", 5), ("use", 1)]);
}

// `a` holds a nested short-form definition, a unit of its own. A reader scrolling from
// `MESSAGE` to `use` passes one definition, so the nested unit takes its parent's place.
#[test]
fn distant_definition_counts_a_nested_definition_with_the_unit_holding_it() {
    let src = "const MESSAGE = \"boom\"\nfunction a()\n    inner(x) = x + 1\n    return inner(1)\nend\nuse() = MESSAGE\n";
    assert_eq!(only(distant(src, (1, 2))).value, Some(1));
}

#[test]
fn distant_definition_respects_deadhead_ignore() {
    let src = format!("# deadhead-ignore: distant_definition\n{FAR}");
    assert!(only(distant(&src, (3, 5))).suppressed);
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn hits(dir: &Path, config: ConfigChoice) -> Vec<Finding> {
    let req = AnalyzeRequest {
        config,
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.to_owned()])
        }
    };
    let found = analyze(&req, &Registry::new()).unwrap().findings;
    found
        .iter()
        .filter(|f| f.metric == "distant_definition")
        .cloned()
        .collect()
}

// `MESSAGE` and its one use sit either side of six definitions. The band is tightened to a
// project that defines beside the use, the layer this opinion belongs in.
#[test]
fn distant_definition_runs_only_when_the_config_enables_it() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("src");
    let mut text = "const MESSAGE = 1\n".to_owned();
    for i in 1..=6 {
        let _ = writeln!(text, "h{i}() = {i}");
    }
    text.push_str("use() = MESSAGE\n");
    write(&src.join("f.jl"), &text);

    assert_eq!(
        hits(&src, ConfigChoice::Given(Config::default())),
        [] as [deadhead_core::Finding; 0]
    );

    let toml = dir.path().join("on.toml");
    write(
        &toml,
        "[rules]\ndistant_definition = true\n\n[bands]\ndistant_definition = [5, 10]\n",
    );
    let on = ConfigChoice::Discover(ConfigSources {
        explicit: Some(toml),
        ..ConfigSources::default()
    });
    assert_eq!(only(hits(&src, on)).value, Some(6));
}

// Without bindings there is no reference to measure a distance from, so the pass says
// nothing rather than reading every definition as adjacent to nothing. Julia's profile
// without its scopes query resolves none.
#[test]
fn distant_definition_says_nothing_without_resolved_bindings() {
    let julia = Registry::new().language("julia").unwrap().clone();
    let bare = CompiledLanguage::new(LanguageProfile::new(
        julia.name,
        &["jl"],
        julia.language,
        julia.query,
    ))
    .unwrap();
    let src = "const M = 1\na() = 1\nb() = M\n";
    let file = digest_file(&bare, &[], &[], Path::new("f.jl"), src.as_bytes(), 0).unwrap();
    assert_eq!(file.index().bindings(), []);
    assert_eq!(
        distant_in(&[file], (0, 1)),
        [] as [deadhead_core::Finding; 0]
    );
}
