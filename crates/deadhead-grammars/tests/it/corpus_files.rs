//! The fixture corpus of every bundled language, analysed end to end. Each planted finding
//! carries an inline `deadhead-expect` marker, and the findings must match the markers
//! exactly. Scoring reads the absolute bands alone (a cut above 1), as the gate does, so the
//! result does not depend on the corpus distribution.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::support;
use deadhead_core::{
    AnalyzeRequest, ConceptName, Config, ConfigChoice, Findings, GrammarSource, Overrides, RuleSet,
    analyze, digest_file, line_of,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use regex::Regex;

/// The metrics whose markers are matched against the findings. `unnatural` is left out: it
/// is a corpus statistic, not a smell with a fixed site to mark.
const MATCHED: [&str; 19] = [
    "cyclomatic",
    "cognitive_complexity",
    "function_length",
    "nesting_depth",
    "parameter_count",
    "boolean_complexity",
    "identical_operands",
    "duplicate_branches",
    "empty_body",
    "empty_catch",
    "stub_marker",
    "return_in_finally",
    "misplaced",
    "scattered",
    "low_cohesion",
    "duplicate",
    "near_duplicate",
    "reimplementation",
    "swallowed_handler",
];

/// Relational metrics a marker may name whose passes are not ported yet, so their markers
/// are read and validated but not matched.
const RELATIONAL: [&str; 0] = [];

/// Metrics about a whole file: a finding matches a `deadhead-expect-file` marker by file
/// alone, whatever lines its locations name.
const FILE_SCOPED: [&str; 2] = ["scattered", "low_cohesion"];

/// Metrics whose finding carries a suggested target as a second location. Only the first
/// location, the flagged unit, is the marked site; the target is a hint.
const FIRST_LOCATION: [&str; 1] = ["misplaced"];

static EXPECT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bdeadhead-expect(-file)?\s*:\s*([\w,\s]+)").unwrap());

fn corpus_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/corpus")
}

fn languages() -> Vec<String> {
    let mut out: Vec<_> = fs::read_dir(corpus_root())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

fn scan(dir: &Path) -> Findings {
    // The opt-in reimplementation pass is on, so its markers are matched too, and one
    // pattern rule realised for every language with a catch construct. The fixtures are
    // smaller than `low_cohesion`'s default floor, so it is lowered to read them.
    let config = Config::from_toml(
        "[rules]\nreimplementation = true\n\n\
         [low_cohesion]\nmin_units = 0\nmin_lines = 0\n\n\
         [patterns.swallowed_handler]\nmessage = \"a handler that calls nothing\"\n",
        Path::new("c.toml"),
    )
    .unwrap()
    .config;
    let patterns = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/patterns");
    let req = AnalyzeRequest {
        pattern_dirs: Some(vec![patterns]),
        config: ConfigChoice::Given(config),
        overrides: Overrides {
            cut: Some(2.0),
            ..Overrides::default()
        },
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.to_owned()])
        }
    };
    analyze(&req, &Registry::new()).unwrap().findings
}

fn source_files(dir: &Path) -> Vec<PathBuf> {
    let registry = Registry::new();
    let mut out: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| registry.for_path(p).is_some())
        .collect();
    out.sort();
    out
}

/// A marked or found site: its file, its line or `None` for the whole file, and its metric.
type Site = (String, Option<usize>, String);

/// Every `(file, line, metric)` marker for a matched metric in `path`'s comments, the line
/// `None` for a file-scoped one. A marker naming no tracked metric fails the test.
fn markers(path: &Path) -> BTreeSet<Site> {
    let registry = Registry::new();
    let profile = registry.for_path(path).unwrap().clone();
    let lang = support::queries::compiled(profile);
    let bytes = fs::read(path).unwrap();
    let d = digest_file(lang, &RuleSet::new(), &[], path, &bytes, 0).unwrap();
    let file = path.to_string_lossy().replace('\\', "/");
    let mut out = BTreeSet::new();
    for &n in d.index()[ConceptName::Comment].nodes() {
        for m in EXPECT.captures_iter(d.tree().text(n, d.source())) {
            let line = m.get(1).is_none().then(|| line_of(d.tree(), n));
            for token in matched_metrics(&file, &m[2]) {
                out.insert((file.clone(), line, token.to_owned()));
            }
        }
    }
    out
}

/// The matched metrics a marker's `list` names. A name no tracked metric has fails the test.
fn matched_metrics<'a>(file: &str, list: &'a str) -> Vec<&'a str> {
    list.split([',', ' ', '\t', '\r', '\n'])
        .filter(|t| !t.is_empty())
        .filter(|token| {
            let known = MATCHED.contains(token) || RELATIONAL.contains(token);
            assert!(known, "{file}: marker names unknown metric {token}");
            MATCHED.contains(token)
        })
        .collect()
}

// A site at line F is expected by a marker at F (trailing) or F - 1 (above); a file-scoped
// finding by a `deadhead-expect-file` marker in its file. Every finding's line lies within its
// file.
#[test]
fn corpus_findings_match_their_markers() {
    for lang in languages() {
        let dir = corpus_root().join(&lang);
        let expected: BTreeSet<_> = source_files(&dir).iter().flat_map(|p| markers(p)).collect();
        let found = scan(&dir);
        let sites = found_sites(&found);
        let unexpected: Vec<_> = sites.iter().filter(|s| !near(&expected, s, -1)).collect();
        let missing: Vec<_> = expected.iter().filter(|s| !near(&sites, s, 1)).collect();
        assert!(
            unexpected.is_empty(),
            "{lang}: findings with no marker {unexpected:?}"
        );
        assert!(
            missing.is_empty(),
            "{lang}: markers with no finding {missing:?}"
        );
        assert!(
            found.unmatched().is_empty(),
            "{lang}: pattern rules matched nothing {:?}",
            found.unmatched()
        );
        assert_lines_in_files(&lang, &found);
    }
}

/// The sites of `found`'s matched findings, each where its marker would sit.
fn found_sites(found: &Findings) -> BTreeSet<Site> {
    found
        .active()
        .iter()
        .filter(|f| MATCHED.contains(&f.metric.as_str()))
        .flat_map(|f| {
            let sites = if FIRST_LOCATION.contains(&f.metric.as_str()) {
                &f.locations[..1]
            } else {
                &f.locations[..]
            };
            let file_scoped = FILE_SCOPED.contains(&f.metric.as_str());
            sites.iter().map(move |l| {
                let line = (!file_scoped).then_some(l.line);
                (l.file.clone(), line, f.metric.clone())
            })
        })
        .collect()
}

/// Whether `set` holds `site`, or holds it `shift` lines away.
fn near(set: &BTreeSet<Site>, (p, l, m): &Site, shift: isize) -> bool {
    set.contains(&(p.clone(), *l, m.clone()))
        || l.is_some_and(|l| {
            let to = l.checked_add_signed(shift);
            set.contains(&(p.clone(), to, m.clone()))
        })
}

/// Asserts every location of `found` lies within its file.
fn assert_lines_in_files(lang: &str, found: &Findings) {
    for l in found.iter().flat_map(|f| &f.locations) {
        let lines = fs::read_to_string(&l.file).unwrap().lines().count();
        assert!(
            (1..=lines).contains(&l.line),
            "{lang}: {l:?} past line {lines}"
        );
    }
}
